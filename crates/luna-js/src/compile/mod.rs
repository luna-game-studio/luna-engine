//! The compiler: from luna's syntax tree to register bytecode, a function at a time and all
//! of a source at once.
//!
//! A binding no closure captures is a register of its function's frame; a captured one is a
//! register that holds a variable reference; a top-level binding of a script is a global,
//! read and written by name. Registers are handed out like a stack: a scope's bindings when
//! it is entered, temporaries above them, and everything above a mark is free again when
//! the mark is restored.

#![forbid(unsafe_code)]

mod class;
mod eval;
mod expr;
mod func;
mod module;
mod pattern;
mod stmt;

use std::collections::{HashMap, HashSet};

use crate::syntax::ast::{BindingIdentifier, IdentifierReference, Program, Span, Statement};
use crate::syntax::scope::{ScopeId, SymbolFlags, SymbolId};
use crate::syntax::{self, Analysis, Arena};

use crate::bytecode::{Builder, Code, CodeKind, Constant, Globals, Label, Op, Reg, Source};
use crate::front::{self, Goal, SyntaxError};
use crate::heap::{Ref, Value};
use crate::module::ModuleInfo;
use crate::runtime::Runtime;
use crate::string::JsString;
pub(crate) use eval::{compile_eval, compile_function};

type Compiled<T = ()> = Result<T, SyntaxError>;

/// The UTF-16 code units of `text`.
fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// Where a binding lives in the frame of the function that declares it.
#[derive(Clone, Copy)]
enum Loc {
    /// Not in a frame: a top-level binding of a script.
    Global,
    /// In this register.
    Reg(Reg),
    /// In the variable reference this register holds.
    Cell(Reg),
    /// Found by its name, as a name no declaration binds is: a `var` or a function of a
    /// sloppy eval's code, which the eval's caller declares.
    Name,
}

/// A binding of a function that a function inside it reaches through a variable reference.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Outer {
    Symbol(SymbolId),
    /// The `arguments` of the function with this scope.
    Arguments(ScopeId),
    /// A value with no name in the source, by its index in [`Compiler::hidden`].
    Hidden(u32),
}

/// How the code being compiled reaches a binding.
#[derive(Clone, Copy)]
enum Var {
    /// By name: a constant's index.
    Global(u32),
    Reg(Reg),
    Cell(Reg),
}

/// A binding as an identifier refers to it.
#[derive(Clone, Copy)]
struct Resolved {
    var: Var,
    /// The constant that names the binding in an error.
    name: u32,
    /// Whether the binding may not be initialised yet when it is reached.
    check: bool,
    /// Whether the binding is a `const`: assigning to it throws.
    constant: bool,
    /// Whether an assignment to the binding does nothing: the name of a function
    /// expression, in sloppy code.
    quiet: bool,
    /// The register that holds the object of a `with` statement or of an eval's variables
    /// the name was found in before the binding, or `undefined` when it was in none; `None`
    /// when no such object can have it.
    found: Option<Reg>,
}

/// The scope a direct eval's code is compiled in: the caller's scopes, whose registers
/// the eval's function captures as its code first reaches each.
struct Outside {
    /// The caller's innermost scope.
    chain: Option<std::rc::Rc<crate::bytecode::EvalNode>>,
    /// The caller's first late register.
    late: u32,
    /// How many scopes of `chain` are in the caller's variable scope.
    var_region: u32,
    /// The hidden value of the object that takes the eval's variables in a function's
    /// sloppy code.
    var_object: Option<u32>,
    new_target: bool,
    super_call: bool,
    /// Whether the eval is called in the value of a class's field.
    field: bool,
    /// The hidden value of each register of the caller's the code reads.
    captured: std::collections::HashMap<u32, u32>,
    /// Those registers, in the order the eval's function captures them.
    regs: Vec<u32>,
}

/// What a statement inside it has to know of a statement being compiled.
enum Control<'a> {
    /// Something `break` or `continue` leaves.
    Target {
        labels: Vec<&'a str>,
        break_to: Label,
        /// Where `continue` goes, when this is a loop.
        continue_to: Option<Label>,
        /// Whether a `break` without a label means this: a loop or a `switch`.
        breakable: bool,
        /// The iterator record of a `for…of` loop: closed by a `break` out of the loop, and
        /// by anything that leaves it further.
        iterator: Option<Reg>,
    },
    /// The iterator record of an array pattern being destructured: closed by whatever
    /// leaves it, such as a generator's `return()` at a `yield` in a default value.
    Iterator(Reg),
    /// The `try` block of a statement with a `catch`: a call in it is not a tail call.
    Protected,
    /// What a `finally` block follows: whatever leaves it enters the block at `block`
    /// first, with where to come back to in `ret`.
    Finally { ret: Reg, block: Label },
}

/// A function being compiled.
struct Func<'a> {
    b: Builder,
    /// The function's scope.
    scope: ScopeId,
    strict: bool,
    kind: CodeKind,
    control: Vec<Control<'a>>,
    /// Where the optional chains being compiled leave for `undefined`.
    chains: Vec<Label>,
    /// The bindings of the functions around this one that it reaches, in the order its
    /// function object holds their variable references, each with the register it is in.
    captures: Vec<(Outer, Reg)>,
    /// The register each of `captures` is in, by what it captures.
    captured: HashMap<Outer, Reg>,
    /// The register of the variable reference `arguments` lives in, when the function has
    /// its own.
    arguments: Option<Reg>,
    /// Where a `return` keeps its value while `finally` blocks run: a register for each
    /// depth of `finally` blocks the `return` is written in, so that a `return` in such a
    /// block, which the block may yet abandon, leaves the value of the one it interrupts.
    returned: Vec<Reg>,
    /// How many `finally` blocks the code being compiled is inside of.
    finalizers: usize,
    /// For a derived class's constructor: the hidden value that is the variable reference
    /// its `this` is in, which `super()` binds.
    this_cell: Option<u32>,
    /// The hidden value that is the function itself, once a function inside it refers to
    /// `super`.
    callee: Option<u32>,
    /// The iterator records of the `for await` loops being compiled: closing one awaits.
    async_records: Vec<Reg>,
    /// In a script or an eval's code: the register of the value of the last statement that
    /// had one, which the code returns.
    completion: Option<Reg>,
    /// Whether the code being compiled is the function's parameters' values.
    in_params: bool,
    /// Whether the code being compiled is the value of a class's field.
    in_field: bool,
    /// The scopes a direct eval's call in the function reaches, as the function reaches
    /// them, by scope and whether the call is in the function's parameters: made once and
    /// shared by the calls in them.
    eval_nodes: std::collections::HashMap<(ScopeId, bool), std::rc::Rc<crate::bytecode::EvalNode>>,
    /// In an eval's code: the scopes of the eval's caller, as the function reaches them.
    outer_node: Option<Option<std::rc::Rc<crate::bytecode::EvalNode>>>,
}

/// Whether a binding with `flags` is a `let`, a `const` or a class's: not initialised
/// before its declaration runs.
fn temporal_dead_zone(flags: SymbolFlags) -> bool {
    let lexical = SymbolFlags::BlockScopedVariable
        | SymbolFlags::ConstVariable
        | SymbolFlags::Class
        | SymbolFlags::ClassName;
    flags.intersects(lexical) && !flags.contains(SymbolFlags::Import)
}

/// What the compiler needs to know of the functions declared in blocks of sloppy code.
struct BlockFunctions {
    /// The `var`, its twin, that each such function's binding in its block also is.
    twins: HashMap<SymbolId, SymbolId>,
    /// The twins made for such functions alone, where no other declaration binds the name:
    /// in global code such a twin is made only where the realm lets it be.
    made: HashSet<SymbolId>,
}

struct Compiler<'a, 'r> {
    rt: &'r mut Runtime,
    analysis: &'a Analysis<'a>,
    /// The bindings of the functions declared in blocks of sloppy code, and their twins.
    blocks: BlockFunctions,
    source: Ref<Source>,
    /// For each symbol, whether a closure captures it.
    captured: Vec<bool>,
    /// For each symbol whose scope has been entered, where it lives.
    locs: Vec<Option<Loc>>,
    /// For each symbol, whether its declaration has been compiled.
    initialized: Vec<bool>,
    /// For each symbol, the instruction that marks its register as not initialised, until a
    /// checked access needs it.
    uninit: Vec<Option<usize>>,
    /// For each symbol, whether it is a parameter that is not initialised when its function
    /// starts: one of a list with a default value or a rest parameter.
    late_params: Vec<bool>,
    /// For each symbol, whether it is the name a function expression binds to itself.
    callee_names: Vec<bool>,
    /// The scopes of the functions that have an `arguments` object.
    names_arguments: Vec<ScopeId>,
    /// The functions being compiled, the innermost last.
    funcs: Vec<Func<'a>>,
    /// The scopes that are a `switch` statement's.
    switches: Vec<ScopeId>,
    /// The labels of the statement about to be compiled.
    labels: Vec<&'a str>,
    /// The values the code keeps that no name in the source binds, such as a class's
    /// private names: the scope of the function that keeps each, and its register there.
    /// A function inside reaches one by capturing it, as it would a variable reference.
    hidden: Vec<(ScopeId, Reg)>,
    /// The private names of the class bodies being compiled, the innermost last: each
    /// name, with the hidden value that is its private name.
    classes: Vec<HashMap<&'a str, u32>>,
    /// The private names of each class body, by its scope.
    class_privates: std::collections::HashMap<ScopeId, HashMap<&'a str, u32>>,
    /// In a module's function: the register of the variable reference of its `export
    /// default` expression's binding, when it has one.
    default_cell: Option<Reg>,
    /// In a module: the hidden value that is the variable reference holding the module,
    /// which `import.meta` reads.
    module_cell: Option<u32>,
    /// The scope of each direct eval's call, by where the call starts.
    eval_calls: HashMap<u32, ScopeId>,
    /// The scopes of the functions of sloppy code that call `eval` directly: each has an
    /// object for the variables the eval declares.
    var_objects: std::collections::HashSet<ScopeId>,
    /// The objects of the `with` statements and of the eval variables around the code
    /// being compiled, the innermost last: each scope that has one, and its hidden value.
    dynamic: Vec<(ScopeId, u32)>,
    /// When the code is an eval's: the scope of its caller.
    outside: Option<Outside>,
    /// The parameters that the body of their function declares again, each with the hidden
    /// value of its variable reference in the parameters, apart from the body's.
    param_cells: std::collections::HashMap<SymbolId, u32>,
    /// In a catch block, each `var` named as the catch's parameter, which its declarations
    /// assign instead.
    catch_names: HashMap<SymbolId, SymbolId>,
}

impl<'a, 'r> Compiler<'a, 'r> {
    fn new(rt: &'r mut Runtime, analysis: &'a Analysis<'a>, source: Ref<Source>) -> Self {
        let symbols = analysis.symbols_len();
        let eval_calls: HashMap<u32, ScopeId> = analysis.eval_calls().iter().copied().collect();
        let var_objects = eval_calls
            .values()
            .map(|scope| analysis.function_scope(*scope))
            .filter(|scope| {
                *scope != analysis.root_scope_id() && !analysis.scope_flags(*scope).is_strict_mode()
            })
            .collect();
        // A binding a function other than its own refers to, or that a direct eval may
        // reach, lives in a variable reference.
        let mut captured: Vec<bool> = (0..symbols)
            .map(|symbol| analysis.captured(SymbolId::new(symbol)))
            .collect();
        for scope in eval_calls.values() {
            for around in analysis.ancestors(*scope) {
                for (_, symbol) in analysis.get_bindings(around) {
                    captured[symbol.index()] = true;
                }
            }
        }
        let blocks = BlockFunctions {
            twins: analysis.annex_b_vars().collect(),
            made: analysis
                .annex_b_vars()
                .map(|(_, twin)| twin)
                .filter(|twin| {
                    analysis
                        .symbol_flags(*twin)
                        .contains(SymbolFlags::AnnexBVar)
                })
                .collect(),
        };
        let mut compiler = Compiler {
            rt,
            analysis,
            blocks,
            source,
            captured,
            locs: vec![None; symbols],
            initialized: vec![false; symbols],
            uninit: vec![None; symbols],
            late_params: vec![false; symbols],
            callee_names: vec![false; symbols],
            names_arguments: Vec::new(),
            funcs: Vec::new(),
            switches: Vec::new(),
            labels: Vec::new(),
            hidden: Vec::new(),
            classes: Vec::new(),
            class_privates: HashMap::new(),
            default_cell: None,
            module_cell: None,
            eval_calls,
            var_objects,
            dynamic: Vec::new(),
            outside: None,
            param_cells: HashMap::new(),
            catch_names: HashMap::new(),
        };
        compiler.names_arguments = compiler.functions_naming_arguments();
        compiler
    }
}

/// The text of `source` as the parser reads it.
fn text_of(source: &Source) -> Result<syntax::Source<'_>, SyntaxError> {
    syntax::Source::from_wtf8(&source.text)
        .map_err(|_| SyntaxError::new("the source is too long to compile", 0))
}

/// Compiles `text`, the source called `name`, to the code of a script or module.
pub(crate) fn compile(
    rt: &mut Runtime,
    name: &str,
    text: &str,
    goal: Goal,
) -> Result<Ref<Code>, (SyntaxError, Ref<Source>)> {
    if goal == Goal::Module {
        return compile_module(rt, name, text).map(|(code, _)| code);
    }
    let source = rt.heap.alloc(Source::new(name, text));
    let compiled = (|| {
        let arena = Arena::new();
        let text = text_of(&source)?;
        let context = syntax::Context::default();
        let read = front::parse(rt, &arena, &text, syntax::Goal::Script, context)?;
        let mut compiler = Compiler::new(rt, &read.parsed.analysis, source.clone());
        compiler.script(&read.parsed.program)
    })();
    compiled.map_err(|error| (error, source))
}

/// Compiles `text`, the module called `name`: the code of its body, and what its records
/// need to know of it.
pub(crate) fn compile_module(
    rt: &mut Runtime,
    name: &str,
    text: &str,
) -> Result<(Ref<Code>, ModuleInfo), (SyntaxError, Ref<Source>)> {
    let source = rt.heap.alloc(Source::new(name, text));
    let compiled = (|| {
        let arena = Arena::new();
        let text = text_of(&source)?;
        let context = syntax::Context::default();
        let read = front::parse(rt, &arena, &text, syntax::Goal::Module, context)?;
        let mut compiler = Compiler::new(rt, &read.parsed.analysis, source.clone());
        compiler.module(&read.parsed.program)
    })();
    compiled.map_err(|error| (error, source))
}

impl<'a> Compiler<'a, '_> {
    fn scoping(&self) -> &'a Analysis<'a> {
        self.analysis
    }

    fn f(&mut self) -> &mut Func<'a> {
        self.funcs.last_mut().expect("a function is being compiled")
    }

    fn emit(&mut self, op: Op, operands: &[u32]) {
        self.f().b.emit(op, operands);
    }

    fn temp(&mut self) -> Reg {
        self.f().b.register()
    }

    fn label(&mut self) -> Label {
        self.f().b.label()
    }

    fn bind(&mut self, label: Label) {
        self.f().b.bind(label);
    }

    fn jump(&mut self, op: Op, register: Option<Reg>, to: Label) {
        match register {
            Some(register) => self.emit(op, &[register, Builder::to(to)]),
            None => self.emit(op, &[Builder::to(to)]),
        }
    }

    fn position(&mut self, span: Span) {
        self.f().b.position(span.start);
    }

    /// `code` on the heap, when it fits under the memory cap.
    fn code(&mut self, mut code: Code) -> Compiled<Ref<Code>> {
        use crate::heap::Accounted;
        code.prepare();
        if !self.rt.fits(Code::SIZE + code.extra()) {
            let at = code.span.0;
            return Err(SyntaxError::stopped(crate::limits::Terminated::Memory, at));
        }
        Ok(self.rt.heap.alloc(code))
    }

    fn unsupported<T>(&self, what: &str, span: Span) -> Compiled<T> {
        Err(SyntaxError::new(
            format!("{what} is not supported"),
            span.start,
        ))
    }

    // Constants.

    fn name_const(&mut self, text: &str) -> u32 {
        self.name_const_utf16(&utf16(text))
    }

    /// The constant of the property key that is the string of these code units.
    fn name_const_utf16(&mut self, units: &[u16]) -> u32 {
        let string = JsString::from_utf16(&mut self.rt.heap, units);
        let name = self.rt.intern(&string);
        self.f().b.constant(Constant::Name(name))
    }

    fn string_const(&mut self, units: &[u16]) -> u32 {
        let string = JsString::from_utf16(&mut self.rt.heap, units);
        self.f().b.constant(Constant::Value(string.into()))
    }

    fn number_const(&mut self, number: f64) -> u32 {
        self.f().b.constant(Constant::Value(Value::number(number)))
    }

    /// Loads `number` into `dst`.
    fn load_number(&mut self, number: f64, dst: Reg) {
        let int = number as i32;
        if f64::from(int) == number && (int != 0 || number.is_sign_positive()) {
            self.emit(Op::LoadInt, &[dst, int.cast_unsigned()]);
        } else {
            let constant = self.number_const(number);
            self.emit(Op::LoadConst, &[dst, constant]);
        }
    }

    fn load_string(&mut self, units: &[u16], dst: Reg) {
        let constant = self.string_const(units);
        self.emit(Op::LoadConst, &[dst, constant]);
    }

    // Scopes and bindings.

    /// Gives each binding of `scope` its place, and returns what [`Compiler::exit_scope`]
    /// needs to free them.
    fn enter_scope(&mut self, scope: ScopeId) -> Reg {
        let mark = self.f().b.top;
        let global = scope == self.scoping().root_scope_id() && self.outside.is_none();
        let mut symbols: Vec<SymbolId> = self
            .scoping()
            .get_bindings(scope)
            .map(|(_, symbol)| symbol)
            .collect();
        symbols.sort_unstable();
        for symbol in symbols {
            if self.locs[symbol.index()].is_some() {
                // A parameter, or the function's own name: placed already.
                continue;
            }
            let lexical = self.is_lexical(symbol);
            let loc = if global {
                Loc::Global
            } else if self.captured[symbol.index()] {
                let register = self.temp();
                let op = if lexical {
                    Op::NewRefUninit
                } else {
                    Op::NewRef
                };
                self.emit(op, &[register]);
                Loc::Cell(register)
            } else {
                let register = self.temp();
                if lexical {
                    self.uninit[symbol.index()] = Some(self.f().b.len());
                    self.emit(Op::LoadUninit, &[register]);
                }
                Loc::Reg(register)
            };
            self.locs[symbol.index()] = Some(loc);
        }
        mark
    }

    /// Frees the registers of the scope that `enter_scope` returned `mark` for, and drops
    /// the marking of each binding that no access checks.
    fn exit_scope(&mut self, scope: ScopeId, mark: Reg) {
        // A scope compiled again, as a `finally` block is, has other registers.
        for in_params in [false, true] {
            self.f().eval_nodes.remove(&(scope, in_params));
        }
        for symbol in self.scoping().get_bindings(scope).map(|(_, symbol)| symbol) {
            if let Some(inst) = self.uninit[symbol.index()].take() {
                self.f().b.drop_inst(inst);
            }
        }
        self.f().b.top = mark;
    }

    /// Whether the binding is a `let`, a `const` or a class: not initialised before its
    /// declaration runs.
    fn is_lexical(&self, symbol: SymbolId) -> bool {
        let flags = self.scoping().symbol_flags(symbol);
        temporal_dead_zone(flags) || self.late_params[symbol.index()]
    }

    /// Whether the binding's scope is a `switch`: its declaration may be compiled and
    /// still not have run when another case reads it.
    fn in_switch(&self, symbol: SymbolId) -> bool {
        self.switches
            .contains(&self.scoping().symbol_scope_id(symbol))
    }

    /// How the function being compiled reaches `symbol`.
    fn symbol(&mut self, symbol: SymbolId) -> Resolved {
        let loc = self.locs[symbol.index()]
            .expect("a binding's scope is entered before it is referred to");
        if let Loc::Name = loc {
            return self.by_name(self.scoping().symbol_name(symbol));
        }
        let home = self
            .scoping()
            .function_scope(self.scoping().symbol_scope_id(symbol));
        let same_function = home == self.f().scope;
        let name = self.name_const(self.scoping().symbol_name(symbol));
        let var = match loc {
            Loc::Global | Loc::Name => Var::Global(name),
            Loc::Reg(register) => Var::Reg(register),
            Loc::Cell(register) if same_function => Var::Cell(register),
            Loc::Cell(_) => Var::Cell(self.capture(Outer::Symbol(symbol))),
        };
        let proven = same_function && self.initialized[symbol.index()] && !self.in_switch(symbol);
        let check = self.is_lexical(symbol) && !proven && !matches!(loc, Loc::Global);
        if check {
            // The marking stays: an access reads it.
            self.uninit[symbol.index()] = None;
        }
        let flags = self.scoping().symbol_flags(symbol);
        let (callee_name, strict) = (self.callee_names[symbol.index()], self.f().strict);
        // An import binding is another module's, which may not be initialised yet.
        let import = flags.contains(SymbolFlags::Import);
        if import {
            self.uninit[symbol.index()] = None;
        }
        Resolved {
            var,
            name,
            check: check || import,
            constant: flags.contains(SymbolFlags::ConstVariable)
                || (callee_name && strict)
                || import,
            quiet: callee_name && !strict,
            found: None,
        }
    }

    /// How the code being compiled reaches `symbol` from where it is: through the objects
    /// of `with` statements and of eval variables between, which may have the name too.
    fn access(&mut self, symbol: SymbolId) -> Resolved {
        let mut resolved = self.symbol(symbol);
        if !matches!(self.locs[symbol.index()], Some(Loc::Name)) {
            let scope = self.scoping().symbol_scope_id(symbol);
            let mut objects = self.objects_inside(Some(scope));
            // In the body, a parameter is behind what the body's evals declare: the second
            // object of evals of its function, made once the parameters are bound.
            if self.late_params[symbol.index()] && !self.param_cells.contains_key(&symbol) {
                let body = self.dynamic.iter().filter(|(object, _)| *object == scope);
                objects.extend(body.skip(1).map(|(_, id)| *id));
            }
            resolved.found = self.find(&objects, resolved.name);
        }
        resolved
    }

    /// The hidden values of the objects of `with` statements and of eval variables around
    /// the code being compiled that are inside `scope`, the innermost first: all of them
    /// when `scope` is `None`.
    fn objects_inside(&self, scope: Option<ScopeId>) -> Vec<u32> {
        let scoping = self.scoping();
        let inside = |object: ScopeId| match scope {
            None => true,
            Some(scope) => scoping.ancestors(object).skip(1).any(|up| up == scope),
        };
        let objects = self
            .dynamic
            .iter()
            .rev()
            .filter(|(object, _)| inside(*object));
        objects.map(|(_, id)| *id).collect()
    }

    /// Looks for the name `name` in the objects `objects`, in their order: the register
    /// that holds the first that has it, or `undefined`.
    fn find(&mut self, objects: &[u32], name: u32) -> Option<Reg> {
        if objects.is_empty() {
            return None;
        }
        let found = self.temp();
        self.emit(Op::LoadUndefined, &[found]);
        for id in objects {
            let object = self.hidden(*id);
            self.emit(Op::ScopeFind, &[found, object, name]);
        }
        Some(found)
    }

    /// How the code being compiled reaches a name no declaration of its own binds: in the
    /// objects around, then in an eval's caller, then among the globals.
    fn by_name(&mut self, text: &str) -> Resolved {
        let name = self.name_const(text);
        let mut objects = self.objects_inside(None);
        let mut resolved = Resolved {
            var: Var::Global(name),
            name,
            check: false,
            constant: false,
            quiet: false,
            found: None,
        };
        let chain = self
            .outside
            .as_ref()
            .and_then(|outside| outside.chain.clone());
        let atom = self.rt.name(text).atom();
        for node in chain.iter().flat_map(|node| node.chain()) {
            if let Some(binding) = node.bindings.get(&atom) {
                // `quiet` marks a function expression's own name, which strict code may not
                // assign either.
                let strict = self.f().strict;
                let id = self.outside_value(binding.register);
                resolved.var = Var::Cell(self.hidden(id));
                resolved.check = binding.lexical;
                resolved.constant = binding.constant || (binding.quiet && strict);
                resolved.quiet = binding.quiet && !strict;
                break;
            }
            for object in &node.objects {
                objects.push(self.outside_value(*object));
            }
        }
        resolved.found = self.find(&objects, name);
        resolved
    }

    fn reference(&mut self, identifier: &IdentifierReference<'a>) -> Resolved {
        let reference = identifier
            .reference_id
            .get()
            .expect("the analysis numbers each reference");
        if let Some(symbol) = self.scoping().get_reference(reference).symbol_id() {
            let resolved = self.access(symbol);
            return resolved;
        }
        if identifier.name == "arguments"
            && let Some((var, owner)) = self.arguments_binding()
        {
            let name = self.name_const("arguments");
            let mut objects = self.objects_inside(Some(owner));
            // In the body, the binding is behind what the body's evals declare, as a
            // parameter is.
            let body = self.dynamic.iter().filter(|(object, _)| *object == owner);
            objects.extend(body.skip(1).map(|(_, id)| *id));
            let found = self.find(&objects, name);
            return Resolved {
                var,
                name,
                check: false,
                constant: false,
                quiet: false,
                found,
            };
        }
        self.by_name(identifier.name)
    }

    fn binding(&mut self, identifier: &BindingIdentifier<'a>) -> (SymbolId, Resolved) {
        let symbol = identifier
            .symbol_id
            .get()
            .expect("the analysis numbers each binding");
        let symbol = self.catch_names.get(&symbol).copied().unwrap_or(symbol);
        // A declaration gives the binding its value without reading the marking.
        let marking = self.uninit[symbol.index()];
        let resolved = self.access(symbol);
        self.uninit[symbol.index()] = marking;
        (symbol, resolved)
    }

    /// The binding a function declaration makes: for one in a block of sloppy code, the
    /// block's.
    fn declared(&mut self, function: &crate::syntax::ast::Function<'a>) -> (SymbolId, Resolved) {
        let symbol = function
            .id
            .as_ref()
            .expect("a declaration has a name")
            .symbol_id
            .get()
            .expect("the analysis numbers each binding");
        self.binding_of(symbol)
    }

    fn binding_of(&mut self, symbol: SymbolId) -> (SymbolId, Resolved) {
        // A declaration gives the binding its value without reading the marking.
        let marking = self.uninit[symbol.index()];
        let resolved = self.symbol(symbol);
        self.uninit[symbol.index()] = marking;
        (symbol, resolved)
    }

    /// Emits `otherwise` for a binding found where the code says, and `on_object` for
    /// one found in the object in `found`, when there may be one.
    fn branch(
        &mut self,
        found: Option<Reg>,
        on_object: impl FnOnce(&mut Self, Reg),
        otherwise: impl FnOnce(&mut Self),
    ) {
        let Some(found) = found else {
            return otherwise(self);
        };
        let (object, end) = (self.label(), self.label());
        self.jump(Op::JumpIfNotUndefined, Some(found), object);
        otherwise(self);
        self.jump(Op::Jump, None, end);
        self.bind(object);
        on_object(self, found);
        self.bind(end);
    }

    /// Reads a binding into `dst`.
    fn read(&mut self, from: Resolved, dst: Reg) {
        let name = from.name;
        self.branch(
            from.found,
            |c, object| c.emit(Op::ScopeGet, &[dst, object, name]),
            |c| c.read_here(from, dst),
        );
    }

    /// Reads a binding into `dst`, where the code says it is.
    fn read_here(&mut self, from: Resolved, dst: Reg) {
        match from.var {
            Var::Global(name) => self.emit(Op::GetGlobal, &[dst, name]),
            Var::Reg(register) => {
                if from.check {
                    self.emit(Op::CheckInit, &[register, from.name]);
                }
                if register != dst {
                    self.emit(Op::Move, &[dst, register]);
                }
            }
            Var::Cell(cell) if from.check => self.emit(Op::LoadRefChecked, &[dst, cell, from.name]),
            Var::Cell(cell) => self.emit(Op::LoadRef, &[dst, cell]),
        }
    }

    /// Assigns the value in `src` to a binding.
    fn write(&mut self, to: Resolved, src: Reg) {
        let name = to.name;
        self.branch(
            to.found,
            |c, object| c.emit(Op::ScopeSet, &[object, name, src]),
            |c| c.write_here(to, src),
        );
    }

    /// Assigns the value in `src` to a binding, where the code says it is.
    fn write_here(&mut self, mut to: Resolved, src: Reg) {
        to.found = None;
        if to.quiet {
            return;
        }
        if to.constant {
            if to.check {
                let scratch = self.temp();
                self.read_here(to, scratch);
            }
            return self.emit(Op::ThrowConstAssign, &[to.name]);
        }
        match to.var {
            Var::Global(name) => self.emit(Op::SetGlobal, &[name, src]),
            Var::Reg(register) => {
                if to.check {
                    self.emit(Op::CheckInit, &[register, to.name]);
                }
                if register != src {
                    self.emit(Op::Move, &[register, src]);
                }
            }
            Var::Cell(cell) if to.check => self.emit(Op::StoreRefChecked, &[cell, src, to.name]),
            Var::Cell(cell) => self.emit(Op::StoreRef, &[cell, src]),
        }
    }

    /// Gives a binding its first value, from `src`: what its declaration does.
    fn initialize(&mut self, symbol: SymbolId, to: Resolved, src: Reg) {
        if to.found.is_some() || matches!(self.locs[symbol.index()], Some(Loc::Name)) {
            // A `var` in a `with` statement, or an eval's: whatever has the name takes it.
            self.write(to, src);
            self.initialized[symbol.index()] = true;
            return;
        }
        match to.var {
            Var::Global(name) if self.is_lexical(symbol) => self.emit(Op::InitGlobal, &[name, src]),
            Var::Global(name) => self.emit(Op::SetGlobal, &[name, src]),
            Var::Reg(register) if register != src => self.emit(Op::Move, &[register, src]),
            Var::Reg(_) => {}
            Var::Cell(cell) => self.emit(Op::StoreRef, &[cell, src]),
        }
        self.initialized[symbol.index()] = true;
    }

    // Functions.

    fn script(&mut self, program: &Program<'a>) -> Compiled<Ref<Code>> {
        let scope = program
            .scope_id
            .get()
            .expect("the analysis numbers each scope");
        let strict = self.scoping().scope_flags(scope).is_strict_mode();
        self.funcs.push(Func::new(scope, strict, CodeKind::Script));
        let mark = self.enter_scope(scope);
        let globals = self.globals(scope, &program.body);
        // Placed after the other registers, which keep their numbers.
        let completion = self.f().b.late_register();
        match program.directives.last() {
            Some(directive) => {
                let units: Vec<u16> = directive.expression.value().units();
                self.load_string(&units, completion);
            }
            None => self.emit(Op::LoadUndefined, &[completion]),
        }
        self.f().completion = Some(completion);
        self.hoist(&program.body, true)?;
        self.run(&program.body)?;
        self.emit(Op::Return, &[completion]);
        self.exit_scope(scope, mark);

        let Func { b, .. } = self.funcs.pop().expect("the script");
        let assembled = b.assemble(program.span.start);
        let name = JsString::from_str(&mut self.rt.heap, "");
        self.code(Code {
            bytes: assembled.bytes,
            constants: assembled.constants,
            registers: assembled.registers,
            params: 0,
            length: 0,
            all_args: false,
            handlers: assembled.handlers,
            positions: assembled.positions,
            feedback: assembled.feedback,
            callees: assembled.callees,
            strict,
            kind: CodeKind::Script,
            name,
            source: self.source.clone(),
            span: (program.span.start, program.span.end),
            globals,
            ic: Default::default(),
            insns: Default::default(),
            starts: Default::default(),
        })
    }

    /// What a script declares at its top level.
    fn globals(&mut self, scope: ScopeId, body: &[Statement<'a>]) -> Globals {
        // A function declared in a block is a `var` here, which the block assigns.
        let declared = body
            .iter()
            .filter_map(|statement| declared_function(statement)?.id.as_ref()?.symbol_id.get());
        let declared: HashSet<SymbolId> = declared.collect();
        let mut globals = Globals::default();
        let mut symbols: Vec<SymbolId> = self
            .scoping()
            .get_bindings(scope)
            .map(|(_, symbol)| symbol)
            .collect();
        symbols.sort_unstable();
        for symbol in symbols {
            let flags = self.scoping().symbol_flags(symbol);
            let name = self.rt.name(self.scoping().symbol_name(symbol));
            if self.is_lexical(symbol) {
                globals
                    .lexicals
                    .push((name, flags.contains(SymbolFlags::ConstVariable)));
            } else if declared.contains(&symbol) {
                globals.functions.push(name);
            } else if self.blocks.made.contains(&symbol) {
                globals.twins.push(name);
            } else {
                globals.vars.push(name);
            }
        }
        globals
    }
}

/// The function `statement` declares, also behind labels.
fn declared_function<'s, 'a>(
    statement: &'s Statement<'a>,
) -> Option<&'s crate::syntax::ast::Function<'a>> {
    match statement {
        Statement::FunctionDeclaration(function) => Some(function),
        Statement::LabeledStatement(labeled) => declared_function(&labeled.body),
        Statement::ExportDeclaration(export) => match &export.declaration {
            crate::syntax::ast::Declaration::FunctionDeclaration(function) => Some(function),
            _ => None,
        },
        Statement::ExportDefaultDeclaration(export) => match &export.declaration {
            crate::syntax::ast::ExportDefaultDeclarationKind::FunctionDeclaration(function)
                if function.id.is_some() =>
            {
                Some(function)
            }
            _ => None,
        },
        _ => None,
    }
}

impl Compiler<'_, '_> {
    /// Charges `units` of fuel for work of the compile's: a compile that runs out stops.
    fn charge(&mut self, units: u64) -> Compiled {
        self.rt.charge(units).map_err(|thrown| {
            let why = thrown
                .terminated
                .expect("a charge fails only when the call ends");
            SyntaxError::stopped(why, 0)
        })
    }

    /// The hidden value of an eval's code that holds what the caller's register `named`
    /// holds: captured by the eval's function the first time its code reaches it.
    fn outside_value(&mut self, named: u32) -> u32 {
        let outside = self.outside.as_mut().expect("an eval's code");
        let register = match named >= crate::bytecode::LATE {
            true => outside.late + (named - crate::bytecode::LATE),
            false => named,
        };
        if let Some(id) = outside.captured.get(&register) {
            return *id;
        }
        let slot = outside.regs.len() as u32;
        outside.regs.push(register);
        let root = &mut self.funcs[0];
        let local = root.b.late_register();
        root.b.emit_first(Op::GetCapture, &[local, slot]);
        self.hidden.push((root.scope, local));
        let id = self.hidden.len() as u32 - 1;
        self.funcs[0].captures.push((Outer::Hidden(id), local));
        self.funcs[0].captured.insert(Outer::Hidden(id), local);
        let outside = self.outside.as_mut().expect("an eval's code");
        outside.captured.insert(register, id);
        id
    }
}
