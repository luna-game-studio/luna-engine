//! Register bytecode: three-address instructions over the registers of a function's frame.
//!
//! An instruction is an opcode and its operands, a byte each. When an operand does not fit
//! a byte the instruction is prefixed with [`Op::Wide`] (two bytes each) or
//! [`Op::ExtraWide`] (four). A jump's operand is the distance from the start of its own
//! instruction. Constants live in a pool per function, and every site that an inline cache
//! or a type feedback can speed up names a feedback slot.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use crate::atom::{Atom, Name};
use crate::heap::{Accounted, Copier, Kind, Nothing, Ref, Trace, Tracer, Value};
use crate::runtime::Runtime;
use crate::string::JsString;

/// What an operand of an instruction is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Operand {
    /// A register of the frame.
    Reg,
    /// An entry of the constant pool.
    Const,
    /// A feedback slot.
    Slot,
    /// A signed distance in bytes from the start of the instruction.
    Jump,
    /// A signed integer.
    Int,
    /// An unsigned count or index.
    Count,
}

/// What a feedback slot is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotKind {
    /// A property read, write or `in`, by name or by key.
    Property,
    /// A global variable read or written.
    Global,
    /// A call or a construct.
    Call,
    /// An arithmetic or comparison operator.
    Operator,
    /// `instanceof`.
    InstanceOf,
}

macro_rules! ops {
    ($($(#[$doc:meta])* $name:ident($($operand:ident),*) $(: $slot:ident)?;)*) => {
        /// The instructions.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(u8)]
        pub enum Op {
            $($(#[$doc])* $name),*
        }

        impl Op {
            const ALL: &'static [Op] = &[$(Op::$name),*];

            /// The instruction's operands, in order.
            pub fn operands(self) -> &'static [Operand] {
                match self {
                    $(Op::$name => &[$(Operand::$operand),*]),*
                }
            }

            /// The instruction's name.
            pub fn name(self) -> &'static str {
                match self {
                    $(Op::$name => stringify!($name)),*
                }
            }

            /// The kind of the feedback slot the instruction names, when it names one.
            pub fn slot(self) -> Option<SlotKind> {
                match self {
                    $(Op::$name => None$(.or(Some(SlotKind::$slot)))?),*
                }
            }
        }
    };
}

ops! {
    /// The operands of the next instruction are two bytes each.
    Wide();
    /// The operands of the next instruction are four bytes each.
    ExtraWide();
    /// Never executed: the assembler leaves it out.
    Nop();

    LoadUndefined(Reg);
    LoadNull(Reg);
    LoadTrue(Reg);
    LoadFalse(Reg);
    /// The marker of a binding not yet initialised.
    LoadUninit(Reg);
    LoadInt(Reg, Int);
    LoadConst(Reg, Const);
    Move(Reg, Reg);
    LoadThis(Reg);
    LoadNewTarget(Reg);
    /// The function that is running.
    LoadCallee(Reg);
    /// What the running function captured when it was created, by position.
    GetCapture(Reg, Count);

    Add(Reg, Reg, Reg, Slot): Operator;
    Sub(Reg, Reg, Reg, Slot): Operator;
    Mul(Reg, Reg, Reg, Slot): Operator;
    Div(Reg, Reg, Reg, Slot): Operator;
    Mod(Reg, Reg, Reg, Slot): Operator;
    Exp(Reg, Reg, Reg, Slot): Operator;
    BitAnd(Reg, Reg, Reg, Slot): Operator;
    BitOr(Reg, Reg, Reg, Slot): Operator;
    BitXor(Reg, Reg, Reg, Slot): Operator;
    Shl(Reg, Reg, Reg, Slot): Operator;
    Shr(Reg, Reg, Reg, Slot): Operator;
    UShr(Reg, Reg, Reg, Slot): Operator;
    Eq(Reg, Reg, Reg, Slot): Operator;
    Ne(Reg, Reg, Reg, Slot): Operator;
    StrictEq(Reg, Reg, Reg, Slot): Operator;
    StrictNe(Reg, Reg, Reg, Slot): Operator;
    Lt(Reg, Reg, Reg, Slot): Operator;
    Le(Reg, Reg, Reg, Slot): Operator;
    Gt(Reg, Reg, Reg, Slot): Operator;
    Ge(Reg, Reg, Reg, Slot): Operator;
    /// `key in object`: the result, the key, the object.
    In(Reg, Reg, Reg, Slot): Property;
    InstanceOf(Reg, Reg, Reg, Slot): InstanceOf;
    Neg(Reg, Reg, Slot): Operator;
    /// Unary `+`: ToNumber.
    Plus(Reg, Reg, Slot): Operator;
    BitNot(Reg, Reg, Slot): Operator;
    Inc(Reg, Reg, Slot): Operator;
    Dec(Reg, Reg, Slot): Operator;
    /// The old value of `x++`: ToNumeric.
    ToNumeric(Reg, Reg, Slot): Operator;
    Not(Reg, Reg);
    TypeOf(Reg, Reg);
    ToString(Reg, Reg);
    /// A computed key, converted before the value it names is evaluated.
    ToPropertyKey(Reg, Reg);
    /// A `TypeError` when the first register holds `null` or `undefined`: the object of a
    /// member that is read and then written, checked before the key in the second register
    /// is converted.
    CheckCoercible(Reg, Reg);

    /// `result = object.name`.
    GetField(Reg, Reg, Const, Slot): Property;
    /// `object.name = value`.
    SetField(Reg, Const, Reg, Slot): Property;
    /// `result = object[key]`.
    GetElem(Reg, Reg, Reg, Slot): Property;
    /// `object[key] = value`.
    SetElem(Reg, Reg, Reg, Slot): Property;
    DeleteField(Reg, Reg, Const);
    DeleteElem(Reg, Reg, Reg);
    NewObject(Reg);
    /// A new `RegExp` over the compiled pattern of a literal.
    NewRegExp(Reg, Const);
    NewArray(Reg);
    /// Appends an element to an array literal.
    ArrayPush(Reg, Reg);
    /// Appends a hole to an array literal.
    ArrayHole(Reg);
    /// A property of an object literal: the object, the name, the value.
    DefineField(Reg, Const, Reg, Slot): Property;
    /// A property of an object literal by a computed key.
    DefineElem(Reg, Reg, Reg);
    /// A getter of an object literal: the object, the key, the function.
    DefineGetter(Reg, Reg, Reg);
    DefineSetter(Reg, Reg, Reg);

    /// A global variable read: a `ReferenceError` when there is none.
    GetGlobal(Reg, Const, Slot): Global;
    /// The read of `typeof name`: `undefined` when there is none.
    GetGlobalOrUndefined(Reg, Const, Slot): Global;
    SetGlobal(Const, Reg, Slot): Global;
    /// Initialises a global `let`, `const` or class binding.
    InitGlobal(Const, Reg);
    /// Whether a global binding has the name.
    HasGlobal(Reg, Const);
    DeleteGlobal(Reg, Const);
    /// Binds a function declaration of global code.
    DefineGlobalFunction(Const, Reg);

    /// A new variable reference holding `undefined`.
    NewRef(Reg);
    /// A new variable reference holding the marker of a binding not yet initialised.
    NewRefUninit(Reg);
    /// A new variable reference holding what another holds: a loop's binding for its next
    /// iteration.
    CopyRef(Reg, Reg);
    LoadRef(Reg, Reg);
    StoreRef(Reg, Reg);
    /// Like `LoadRef`, with a `ReferenceError` naming the constant when the binding is not
    /// initialised.
    LoadRefChecked(Reg, Reg, Const);
    StoreRefChecked(Reg, Reg, Const);
    /// A `ReferenceError` naming the constant when the register holds the marker.
    CheckInit(Reg, Const);
    /// A `TypeError`: an assignment to the constant binding named.
    ThrowConstAssign(Const);

    Jump(Jump);
    JumpIfTrue(Reg, Jump);
    JumpIfFalse(Reg, Jump);
    JumpIfNullish(Reg, Jump);
    JumpIfNotUndefined(Reg, Jump);
    /// Enters a `finally` block: stores where to come back to, and jumps.
    Gosub(Reg, Jump);
    /// Leaves a `finally` block for where `Gosub` came from.
    Ret(Reg);
    Throw(Reg);
    /// Throws a value a handler took, from where it was first thrown.
    Rethrow(Reg);
    Return(Reg);

    /// The result, the function, `this`, the first argument's register, their count.
    Call(Reg, Reg, Reg, Reg, Count, Slot): Call;
    /// The result, the constructor, the first argument's register, their count.
    Construct(Reg, Reg, Reg, Count, Slot): Call;
    /// A call whose result is the running function's: the frame is reused.
    TailCall(Reg, Reg, Reg, Count, Slot): Call;
    /// A function object for the code named, with no captured variable yet.
    Closure(Reg, Const);
    /// Adds the variable reference in the second register to what the function object in
    /// the first captures.
    Capture(Reg, Reg);
    /// The `arguments` object of strict code and of functions with other than simple
    /// parameters.
    CreateArguments(Reg);
    /// The `arguments` object whose elements are the parameters: the result, and the first
    /// of the registers that hold each parameter's variable reference.
    CreateMappedArguments(Reg, Reg);
    /// An array of the arguments from the one numbered on.
    CreateRest(Reg, Count);

    /// What a `for…in` loop walks: the keys of the object in the second register.
    ForInStart(Reg, Reg);
    /// The next key of the walk in the second register, or a jump when there is none left.
    ForInNext(Reg, Reg, Jump);

    /// An iterator record in three registers from the first one on (the iterator, its
    /// `next`, whether it is done) for the iterable in the second.
    GetIterator(Reg, Reg);
    /// The next value of the iterator record in the second register, or `undefined` once
    /// it is done.
    IteratorStep(Reg, Reg);
    /// The next value of the iterator record in the second register, or a jump when it is
    /// done.
    IteratorNext(Reg, Reg, Jump);
    /// Closes the iterator record unless it is done, after a normal completion.
    IteratorClose(Reg);
    /// Closes the iterator record unless it is done, after a throw: what closing throws is
    /// ignored.
    IteratorCloseQuietly(Reg);
    /// An array of the values the iterator record in the second register still gives.
    IteratorRest(Reg, Reg);
    /// Appends every value of the iterable in the second register to an array literal.
    ArraySpread(Reg, Reg);
    /// The result, the function, `this`, an array of the arguments.
    CallArray(Reg, Reg, Reg, Reg, Slot): Call;
    /// The result, the constructor, an array of the arguments.
    ConstructArray(Reg, Reg, Reg, Slot): Call;
    /// Copies the own enumerable properties of the second register's value to the object
    /// in the first, but for the keys in the count of registers from the third on.
    CopyDataProperties(Reg, Reg, Reg, Count);
    /// A `TypeError` when the register holds `null` or `undefined`: what an object pattern
    /// destructures.
    CheckObjectCoercible(Reg);
    /// Names the function in the first register after the property key in the second, with
    /// `get ` (1) or `set ` (2) before it.
    SetFunctionName(Reg, Reg, Int);
    /// The template object of a tagged template's site.
    GetTemplate(Reg, Const);

    /// Makes the object in the second register the home object of the method in the first.
    SetHome(Reg, Reg);
    /// The instance initializer of the class constructor in the second register, or
    /// `undefined`.
    GetFields(Reg, Reg);
    /// Gives the class constructor in the first register its instance initializer.
    SetFields(Reg, Reg);
    /// For a class's heritage in the third register: the prototype of its prototype in the
    /// first, and the prototype of its constructor in the second.
    ClassHeritage(Reg, Reg, Reg);
    /// Makes the function in the first register a class constructor whose prototype is the
    /// second register's value and whose `prototype` is the object in the third.
    MakeClass(Reg, Reg, Reg);
    /// A new object whose prototype is the second register's value.
    NewObjectProto(Reg, Reg);
    /// A class's method on the object in the first register, under the key in the second:
    /// the function in the third as a method (0), getter (1) or setter (2), not enumerable.
    DefineMethod(Reg, Reg, Reg, Int);
    /// A class's field: the object, the key, the value; a `TypeError` when it cannot be.
    InitField(Reg, Reg, Reg);
    /// A new private name, described by the constant.
    NewPrivateName(Reg, Const);
    /// `result = object.#name`: the result, the object, the name.
    GetPrivate(Reg, Reg, Reg);
    /// `object.#name = value`: the object, the name, the value.
    SetPrivate(Reg, Reg, Reg);
    /// `#name in object`: the result, the name, the object.
    HasPrivate(Reg, Reg, Reg);
    /// Adds a private field: the object, the name, the value.
    AddPrivate(Reg, Reg, Reg);
    /// Adds a private method (0), getter (1) or setter (2): the object, the name, the
    /// function.
    AddPrivateMethod(Reg, Reg, Reg, Int);
    /// The prototype of the home object of the method in the second register: where
    /// `super.x` is looked up.
    SuperBase(Reg, Reg);
    /// `super[key]`: the result, the base, the key, `this`.
    GetSuper(Reg, Reg, Reg, Reg);
    /// `super[key] = value`: the base, the key, the value, `this`.
    SetSuper(Reg, Reg, Reg, Reg);
    /// The prototype of the constructor in the second register: what `super()` constructs.
    SuperConstructor(Reg, Reg);
    /// `super(...)`: the result, the constructor, `new.target`, an array of the arguments.
    SuperConstruct(Reg, Reg, Reg, Reg);
    /// Binds the `this` the variable reference in the first register holds to the value in
    /// the second: a `ReferenceError` when it is bound already.
    InitThis(Reg, Reg);
    /// Throws a `ReferenceError` that the constant says.
    ThrowReferenceError(Const);

    /// Makes the generator object of a generator function's running frame, which then
    /// suspends with it as the call's result.
    InitialYield();
    /// Suspends the generator with `{ value, done: false }` of the second register; once
    /// resumed, the first holds the value sent in and the register after it how it was
    /// resumed: 0 `next`, 1 `throw`, 2 `return`.
    Yield(Reg, Reg);
    /// As `Yield`, with the iterator result in the second register given as it is.
    YieldResult(Reg, Reg);
    /// After a `yield` that left the sent value in the register: goes on for `next`, throws
    /// it for `throw`, and jumps for `return`.
    ResumeAbrupt(Reg, Jump);
    /// A step of `yield*` with the iterator record in the second register and the sent
    /// value and how in the third and the one after it: the inner iterator's result in the
    /// first, to yield; or its value in the first and a jump to the first target when it is
    /// done, or to the second when the generator is to return it.
    YieldStar(Reg, Reg, Reg, Jump, Jump);

    /// Starts an async function's call: the promise it gives, which its frame settles.
    AsyncStart();
    /// `await` of the value in the second register: suspends until it settles; once
    /// resumed, the first holds its value and the register after it 0, or the reason and 1.
    Await(Reg, Reg);
    /// An async generator's `yield` of the value in the second register, awaited already:
    /// settles the oldest request, then goes on with the next one or suspends; the first
    /// register and the one after it receive how, as for `Yield`.
    AsyncYield(Reg, Reg);
    /// Throws a `TypeError` that the constant says.
    ThrowTypeError(Const);
    /// The iterator record of `for await` and an async generator's `yield*` in the three
    /// registers from the first, for the value in the second: from `[Symbol.asyncIterator]`,
    /// or a sync iterator made async.
    GetAsyncIterator(Reg, Reg);
    /// Calls the record's `next` (in the second register's record) into the first register,
    /// marking the record done until a value comes.
    IteratorCall(Reg, Reg);
    /// The value of the iterator result in the second register, into the first; a jump when
    /// it is done, and the record in the third no longer done when it is not.
    IteratorValue(Reg, Reg, Reg, Jump);
    /// For closing an async iterator: calls the record's `return` into the first register,
    /// or jumps when the record is done or has no `return`.
    AsyncCloseCall(Reg, Reg, Jump);
    /// A `TypeError` unless the register holds an object.
    CheckObject(Reg);
    /// A step of an async generator's `yield*`: as `YieldStar` up to the call, whose result
    /// is then awaited; jumps to the first target for a `throw` the inner iterator has no
    /// method for, to the second for a `return` it has none for.
    YieldStarCall(Reg, Reg, Reg, Jump, Jump);
    /// After the awaited result of `YieldStarCall` in the first register: its value in the
    /// first, and a jump to the first target when it is done after `next` or `throw`, to
    /// the second after `return`; the register in the second and the one after it are how.
    YieldStarResult(Reg, Reg, Jump, Jump);
    /// Jumps when the generator was resumed with `return`, its value in the register.
    JumpIfReturned(Reg, Jump);
    /// `__proto__: value` in an object literal: the prototype of the new object in the first
    /// register becomes the second's value when that is an object or `null`.
    SetLiteralProto(Reg, Reg);
    /// Gives the global `var` twin of a function declared in a block the value in the
    /// register, when the script's instantiation made the twin.
    SetGlobalTwin(Const, Reg);
    /// `import(specifier, options)`: the result, the specifier, the options.
    ImportCall(Reg, Reg, Reg);
    /// `import.meta` of the module whose variable reference is in the second register.
    ImportMeta(Reg, Reg);
    /// A call of what a name `eval` resolves to: the result, the function, `this`, the
    /// first argument's register, their count, and the constant that describes the scope
    /// of the call for the code a direct eval compiles.
    CallEval(Reg, Reg, Reg, Reg, Count, Const);
    /// `CallEval` with the arguments in an array, for a call with a spread argument.
    CallEvalArray(Reg, Reg, Reg, Reg, Const);
    /// Where a name is found among the objects of `with` statements and the variables an
    /// eval declared: the first register, while it holds `undefined`, becomes the object in
    /// the second when that has the named binding.
    ScopeFind(Reg, Reg, Const);
    /// Reads the named binding of the object in the second register, which `ScopeFind`
    /// found: `undefined`, or in strict code a `ReferenceError`, once it is gone.
    ScopeGet(Reg, Reg, Const);
    /// Assigns the named binding of the object in the first register.
    ScopeSet(Reg, Const, Reg);
    /// `delete name` for a binding of the object in the second register.
    ScopeDelete(Reg, Reg, Const);
    /// The `this` of a call of a name found in the object in the second register: the
    /// object of a `with` statement, else `undefined`.
    ScopeThis(Reg, Reg);
    /// A new object for the variables a sloppy direct eval declares in a function.
    NewVarScope(Reg);
    /// Declares a variable of an eval's in the object of its function's variables, as
    /// `undefined` unless it has the variable already.
    ScopeDeclare(Reg, Const);
    /// Binds a function an eval declares in the object of its function's variables.
    ScopeDefine(Reg, Const, Reg);
    /// The object a `with` statement is about: a `TypeError` for `null` and `undefined`.
    WithObject(Reg, Reg);
    /// Jumps unless the register holds the current realm's `eval`.
    JumpIfNotEval(Reg, Jump);
}

impl Op {
    /// The instruction a byte encodes.
    pub fn from_byte(byte: u8) -> Op {
        Op::ALL[byte as usize]
    }
}

/// An entry of a constant pool.
pub enum Constant {
    /// A string or a number.
    Value(Value),
    /// A property key or a variable's name.
    Name(Name),
    /// A nested function.
    Code(Ref<Code>),
    /// A tagged template's strings: each cooked one (`None` where an escape is invalid), and
    /// each raw one.
    Template(Box<[Option<JsString>]>, Box<[JsString]>),
    /// The scope a direct eval runs in.
    Eval(Box<EvalScope>),
}

/// The scope of a direct eval's call, as the code the eval compiles reaches it: the
/// bindings visible there, the objects names may be found in, and where the eval's own
/// variables go. Registers are the calling frame's, as the compiler names them: one from
/// `LATE` on is the register `late + (named - LATE)`.
pub struct EvalScope {
    /// Whether the code that calls is strict: then so is the eval's.
    pub strict: bool,
    /// The innermost scope of the call, which leads to those around it.
    pub chain: Option<Rc<EvalNode>>,
    /// How many scopes of `chain`, from the innermost, are in the variable scope of the
    /// call: a lexical binding of those a `var` of the eval's may not have the name of.
    pub var_region: u32,
    /// In sloppy code in a function: the register of the object that takes the variables
    /// the eval declares; `None` when they are the global object's.
    pub var_object: Option<u32>,
    /// In a derived class's constructor: the register of the variable reference of `this`.
    pub this_cell: Option<u32>,
    /// In a function that is not an arrow: the register of the function, whose home object
    /// `super` starts from.
    pub callee: Option<u32>,
    /// Whether `new.target` may be used: the call is in a function.
    pub new_target: bool,
    /// Whether `super()` may be called: the call is in a derived class's constructor.
    pub super_call: bool,
    /// Whether the call is in the parameters of a function that has an `arguments`
    /// object, which a `var` of the eval's may not name then.
    pub parameters: bool,
    /// Whether the call is in the value of a class's field, where the eval's code may not
    /// name `arguments`.
    pub field: bool,
    /// The first late register of the calling function, set when it is assembled.
    pub late: u32,
    /// The bytes of the scopes of `chain` this call made, which its code counts: scopes are
    /// shared by the calls of a function in them.
    pub own: u64,
}

impl EvalScope {
    /// The register the compiler named `named`.
    pub fn register(&self, named: u32) -> u32 {
        match named >= LATE {
            true => self.late + (named - LATE),
            false => named,
        }
    }
}

/// One scope of an [`EvalScope`], as a function reaches it.
pub struct EvalNode {
    /// Its bindings, by name.
    pub bindings: HashMap<Atom, EvalBinding>,
    /// The registers of the objects of a `with` statement or of a function's eval variables
    /// a name is looked for in after the bindings.
    pub objects: Vec<u32>,
    /// The private names of a class's body, without their `#`, each with the register of
    /// its value.
    pub private: HashMap<String, u32>,
    /// The variable scope it is in, by a number the compiler gives.
    pub var_scope: u32,
    /// How many scopes from this one out are in its variable scope.
    pub region: u32,
    /// The scope around it.
    pub parent: Option<Rc<EvalNode>>,
}

impl EvalNode {
    /// The scopes from this one out.
    pub fn chain(&self) -> impl Iterator<Item = &EvalNode> {
        std::iter::successors(Some(self), |node| node.parent.as_deref())
    }

    /// The bytes it is counted as.
    pub fn size(&self) -> u64 {
        64 + 48 * (self.bindings.len() + self.private.len()) as u64 + 4 * self.objects.len() as u64
    }
}

/// A binding an eval's code may reach.
pub struct EvalBinding {
    pub name: Name,
    /// The register of its variable reference.
    pub register: u32,
    /// A `let`, `const` or class: not initialised before its declaration runs, and no `var`
    /// of an eval in its scope may have its name.
    pub lexical: bool,
    /// Assigning to it throws.
    pub constant: bool,
    /// Assigning to it does nothing: the name of a function expression in sloppy code.
    pub quiet: bool,
}

/// Where an instruction range hands an exception to.
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    /// The first byte of the range.
    pub start: u32,
    /// The byte after the range.
    pub end: u32,
    /// Where the handler's code is.
    pub target: u32,
    /// The register that gets the exception.
    pub register: u32,
}

/// The text a script or module was compiled from.
pub struct Source {
    /// What the source is called in positions: a file's name.
    pub name: String,
    /// The text, in WTF-8: UTF-8 in which a lone surrogate is the three bytes of its code
    /// point.
    pub text: Vec<u8>,
    /// The offset each line starts at.
    line_starts: Vec<u32>,
}

impl Source {
    /// A source called `name`.
    pub fn new(name: &str, text: &str) -> Source {
        Source::from_wtf8(name, text.as_bytes().to_vec())
    }

    /// A source called `name` whose text is `text`, in WTF-8.
    pub(crate) fn from_wtf8(name: &str, text: Vec<u8>) -> Source {
        let mut line_starts = vec![0];
        let mut at = 0;
        while at < text.len() {
            let terminator = match text[at] {
                b'\n' => 1,
                b'\r' if text.get(at + 1) != Some(&b'\n') => 1,
                0xE2 if text.get(at + 1) == Some(&0x80)
                    && matches!(text.get(at + 2), Some(0xA8 | 0xA9)) =>
                {
                    3
                }
                _ => 0,
            };
            at += terminator.max(1);
            if terminator > 0 {
                line_starts.push(at as u32);
            }
        }
        Source {
            name: name.to_string(),
            text,
            line_starts,
        }
    }

    /// The text as the parser reads it.
    pub(crate) fn syntax(&self) -> crate::syntax::Source<'_> {
        crate::syntax::Source::from_wtf8(&self.text).expect("a source's text is WTF-8")
    }

    /// The code units of the text from the byte `start` to `end`.
    pub fn units(&self, start: u32, end: u32) -> Vec<u16> {
        self.syntax().to_utf16(start, end)
    }

    /// The byte where the code unit `index` of the text from the byte `start` is.
    pub fn byte_of_unit(&self, start: u32, index: usize) -> u32 {
        let (mut at, mut count) = (start as usize, 0);
        while count < index && at < self.text.len() {
            let width = match self.text[at] {
                0..0x80 => 1,
                0xC0..0xE0 => 2,
                0xE0..0xF0 => 3,
                _ => 4,
            };
            (at, count) = (at + width, count + if width == 4 { 2 } else { 1 });
        }
        at as u32
    }

    /// The line and the column of the byte at `offset`, both counted from 1; the column in
    /// UTF-16 code units.
    pub fn position(&self, offset: u32) -> (u32, u32) {
        let line = self.line_starts.partition_point(|start| *start <= offset) - 1;
        let start = self.line_starts[line];
        let end = offset.min(self.text.len() as u32);
        let column = self.units(start, end.max(start)).len() as u32 + 1;
        (line as u32 + 1, column)
    }
}

impl Accounted for Source {
    const SIZE: u64 = 104;

    fn extra(&self) -> u64 {
        (self.name.len() + self.text.len() + 4 * self.line_starts.len()) as u64
    }
}

impl Trace for Source {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}

    const COPIES: bool = true;

    fn copy(&self, _: &mut Copier<'_>) -> Source {
        Source {
            name: self.name.clone(),
            text: self.text.clone(),
            line_starts: self.line_starts.clone(),
        }
    }
}

/// How a function's code is to be run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CodeKind {
    /// The statements of a script.
    Script,
    /// A function that `new` can be applied to.
    Function,
    /// An arrow function: `this` and `new.target` are those of where it was created.
    Arrow,
    /// A method, a getter or a setter: called, never constructed.
    Method,
    /// The constructor of a class without `extends`: constructed, never called.
    BaseConstructor,
    /// The constructor of a class with `extends`: `this` is bound by `super()`.
    DerivedConstructor,
    /// A generator function or method: a call makes a generator object.
    Generator,
    /// An async function or method: a call gives a promise.
    Async,
    /// An async arrow function.
    AsyncArrow,
    /// An async generator function or method.
    AsyncGenerator,
    /// The code of an eval: `this` and `new.target` are those of where it is called.
    Eval,
}

impl CodeKind {
    /// Whether the code is an arrow's: `this` and `new.target` are where it was made.
    pub fn is_arrow(self) -> bool {
        matches!(
            self,
            CodeKind::Arrow | CodeKind::AsyncArrow | CodeKind::Eval
        )
    }

    /// Whether a call of the code gives a promise its frame settles.
    pub fn is_async(self) -> bool {
        matches!(self, CodeKind::Async | CodeKind::AsyncArrow)
    }

    /// Whether a call of the code makes a generator object.
    pub fn is_generator(self) -> bool {
        matches!(self, CodeKind::Generator | CodeKind::AsyncGenerator)
    }

    /// Whether the code's frame may suspend and move off the value stack.
    pub fn suspends(self) -> bool {
        self.is_async() || self.is_generator()
    }

    /// Whether `new` can be applied to a function of this code.
    pub fn constructs(self) -> bool {
        matches!(
            self,
            CodeKind::Function | CodeKind::BaseConstructor | CodeKind::DerivedConstructor
        )
    }

    /// Whether the code is a class's constructor, which a call without `new` refuses.
    pub fn is_class_constructor(self) -> bool {
        matches!(
            self,
            CodeKind::BaseConstructor | CodeKind::DerivedConstructor
        )
    }
}

/// The compiled form of a function or a script.
pub struct Code {
    /// The instructions.
    pub bytes: Box<[u8]>,
    /// The constant pool.
    pub constants: Box<[Constant]>,
    /// How many registers a frame has.
    pub registers: u32,
    /// How many parameters the function declares: an argument's register is its position.
    pub params: u32,
    /// What `length` the function object has.
    pub length: u32,
    /// Whether a frame keeps every argument after its registers: the function has
    /// `arguments` or a rest parameter.
    pub all_args: bool,
    /// The handlers, innermost first.
    pub handlers: Box<[Handler]>,
    /// For runs of instructions, the source offset they come from: pairs of unsigned
    /// LEB128 numbers, how far the instruction is after the one before and the zigzag
    /// encoding of how far the source offset is.
    pub positions: Box<[u8]>,
    /// The kind of each feedback slot.
    pub feedback: Box<[SlotKind]>,
    /// For the calls whose source names what they call: the call's feedback slot and the
    /// constant that is the name, in the order of the slots.
    pub callees: Box<[(u32, u32)]>,
    /// Whether the code is strict.
    pub strict: bool,
    pub kind: CodeKind,
    /// The function's name.
    pub name: JsString,
    pub source: Ref<Source>,
    /// The part of the source the function is: what `toString` returns.
    pub span: (u32, u32),
    /// What a script declares at the top level.
    pub globals: Globals,
    /// What each feedback slot remembers.
    pub(crate) ic: Box<crate::ic::Feedback>,
    /// The instructions decoded, which the interpreter runs: a jump's operand is the index
    /// of the instruction it goes to.
    pub(crate) insns: Box<[Insn]>,
    /// Where each decoded instruction starts in `bytes`.
    pub(crate) starts: Box<[u32]>,
}

/// An instruction decoded: its opcode and operands, a jump's the index of its target, and
/// the superinstruction it starts, if any.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Insn {
    pub(crate) op: Op,
    pub(crate) fused: Fused,
    pub(crate) a: [u32; 6],
}

/// A superinstruction: an instruction and the ones after it that the interpreter runs as one
/// when their operands allow, each part with the charges and feedback it has alone. No
/// instruction but the first is a jump's target, so nothing enters it in the middle; the
/// instructions keep their own forms, which run when a part cannot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Fused {
    None,
    /// A comparison, and a branch on its result.
    CompareBranch,
    /// An integer loaded, a comparison with it, and a branch on the result.
    IntCompareBranch,
    /// A global loaded, and its element read.
    GlobalElement,
    /// `this` loaded, and its property read.
    ThisField,
    /// Two moves.
    MoveMove,
}

/// The bytes the decoded form of an instruction is counted as.
const INSN_SIZE: u64 = (size_of::<Insn>() + 4) as u64;

/// The global declarations of a script.
#[derive(Default)]
pub struct Globals {
    /// The `var` names, function declarations included.
    pub vars: Vec<Name>,
    /// The function declarations' names.
    pub functions: Vec<Name>,
    /// The `let`, `const` and class names, and whether each is a constant.
    pub lexicals: Vec<(Name, bool)>,
    /// The names of the `var` twins of functions declared in blocks (ECMA-262 B.3.2.2):
    /// each made only where no global lexical binding has the name and the global object
    /// can take it, and skipped, with no error, otherwise.
    pub twins: Vec<Name>,
    /// Whether the bindings may be deleted: those an eval declares.
    pub deletable: bool,
}

impl Accounted for Code {
    const SIZE: u64 = 312;

    fn extra(&self) -> u64 {
        let tables = 16 * self.constants.len() + 16 * self.handlers.len();
        let calls = 8 * self.callees.len();
        let scopes: u64 = self
            .constants
            .iter()
            .map(|constant| match constant {
                Constant::Eval(scope) => scope.own,
                _ => 0,
            })
            .sum();
        (self.bytes.len() + tables + calls + self.positions.len() + self.feedback.len()) as u64
            + scopes
            + self.ic.size()
            + INSN_SIZE * self.insns.len() as u64
    }
}

impl Trace for Code {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> Code {
        let constants: Box<[Constant]> = (self.constants.iter())
            .map(|constant| constant.copy(copier))
            .collect();
        let names = |names: &[Name], copier: &mut Copier<'_>| {
            names.iter().map(|name| name.copy(copier)).collect()
        };
        let globals = Globals {
            vars: names(&self.globals.vars, copier),
            functions: names(&self.globals.functions, copier),
            lexicals: (self.globals.lexicals.iter())
                .map(|(name, constant)| (name.copy(copier), *constant))
                .collect(),
            twins: names(&self.globals.twins, copier),
            deletable: self.globals.deletable,
        };
        Code {
            bytes: self.bytes.clone(),
            constants,
            registers: self.registers,
            params: self.params,
            length: self.length,
            all_args: self.all_args,
            handlers: self.handlers.clone(),
            positions: self.positions.clone(),
            feedback: self.feedback.clone(),
            callees: self.callees.clone(),
            strict: self.strict,
            kind: self.kind,
            name: self.name.copy(copier),
            source: copier.cell(&self.source),
            span: self.span,
            globals,
            ic: Box::new(crate::ic::Feedback::new(&self.feedback)),
            insns: self.insns.clone(),
            starts: self.starts.clone(),
        }
    }
}

impl Constant {
    /// The constant's copy for the heap `copier` copies into.
    fn copy(&self, copier: &mut Copier<'_>) -> Constant {
        match self {
            Constant::Value(value) => Constant::Value(copier.value(value)),
            Constant::Name(name) => Constant::Name(name.copy(copier)),
            Constant::Code(code) => Constant::Code(copier.cell(code)),
            Constant::Template(cooked, raw) => Constant::Template(
                (cooked.iter())
                    .map(|string| string.as_ref().map(|string| string.copy(copier)))
                    .collect(),
                raw.iter().map(|string| string.copy(copier)).collect(),
            ),
            Constant::Eval(scope) => Constant::Eval(Box::new(EvalScope {
                strict: scope.strict,
                chain: scope.chain.as_ref().map(|node| node.copy(copier)),
                var_region: scope.var_region,
                var_object: scope.var_object,
                this_cell: scope.this_cell,
                callee: scope.callee,
                new_target: scope.new_target,
                super_call: scope.super_call,
                parameters: scope.parameters,
                field: scope.field,
                late: scope.late,
                own: scope.own,
            })),
        }
    }
}

impl EvalNode {
    /// The node's copy, and its parents', for the heap `copier` copies into.
    fn copy(&self, copier: &mut Copier<'_>) -> Rc<EvalNode> {
        let bindings = self.bindings.iter().map(|(atom, binding)| {
            let copy = EvalBinding {
                name: binding.name.copy(copier),
                register: binding.register,
                lexical: binding.lexical,
                constant: binding.constant,
                quiet: binding.quiet,
            };
            (*atom, copy)
        });
        Rc::new(EvalNode {
            bindings: bindings.collect(),
            objects: self.objects.clone(),
            private: self.private.clone(),
            var_scope: self.var_scope,
            region: self.region,
            parent: self.parent.as_ref().map(|parent| parent.copy(copier)),
        })
    }
}

impl Code {
    /// The value at `index` of the constant pool.
    pub fn value(&self, index: u32) -> &Value {
        match &self.constants[index as usize] {
            Constant::Value(value) => value,
            _ => panic!("the constant is a value"),
        }
    }

    /// The name at `index` of the constant pool.
    pub fn name(&self, index: u32) -> &Name {
        match &self.constants[index as usize] {
            Constant::Name(name) => name,
            _ => panic!("the constant is a name"),
        }
    }

    /// The nested function at `index` of the constant pool.
    pub fn code(&self, index: u32) -> &Ref<Code> {
        match &self.constants[index as usize] {
            Constant::Code(code) => code,
            _ => panic!("the constant is a function"),
        }
    }

    /// The strings of the tagged template at `index` of the constant pool.
    pub fn template(&self, index: u32) -> (&[Option<JsString>], &[JsString]) {
        match &self.constants[index as usize] {
            Constant::Template(cooked, raw) => (cooked, raw),
            _ => panic!("the constant is a template"),
        }
    }

    /// The source offset the instruction at `pc` comes from.
    pub fn offset_at(&self, pc: u32) -> u32 {
        let mut bytes = self.positions.iter();
        let mut number = || {
            let (mut value, mut shift) = (0_u32, 0);
            for byte in bytes.by_ref() {
                value |= u32::from(byte & 0x7F) << shift;
                shift += 7;
                if byte & 0x80 == 0 {
                    return Some(value);
                }
            }
            None
        };
        let (mut at, mut offset) = (0_u32, self.span.0);
        while let (Some(ahead), Some(moved)) = (number(), number()) {
            at += ahead;
            if at > pc {
                break;
            }
            let moved = (moved >> 1).cast_signed() ^ -(moved & 1).cast_signed();
            offset = offset.wrapping_add_signed(moved);
        }
        offset
    }

    /// The name the source gives what the call with the feedback slot `slot` calls.
    pub fn callee(&self, slot: u32) -> Option<&Name> {
        let found = self.callees.binary_search_by_key(&slot, |(slot, _)| *slot);
        found.ok().map(|index| self.name(self.callees[index].1))
    }

    /// Decodes every instruction for the interpreter, with the feedback's sites: what a
    /// compiled code gets before it runs.
    pub(crate) fn prepare(&mut self) {
        self.ic = Box::new(crate::ic::Feedback::new(&self.feedback));
        let mut starts = Vec::new();
        let mut pc = 0;
        while pc < self.bytes.len() {
            starts.push(pc as u32);
            pc = self.decode(pc).2;
        }
        let index = |byte: usize| {
            starts
                .binary_search(&(byte as u32))
                .expect("an instruction's start")
        };
        let insns = starts
            .iter()
            .map(|&at| {
                let (op, mut a, _) = self.decode(at as usize);
                for (operand, kind) in a.iter_mut().zip(op.operands()) {
                    if *kind == Operand::Jump {
                        let target =
                            (at as usize).wrapping_add_signed(operand.cast_signed() as isize);
                        *operand = index(target) as u32;
                    }
                }
                Insn {
                    op,
                    fused: Fused::None,
                    a,
                }
            })
            .collect();
        self.insns = insns;
        self.starts = starts.into();
        self.fuse();
    }

    /// Marks the superinstructions: the pairs of instructions run most often together in
    /// luna's shapes and example modules, where the second is no jump's target.
    fn fuse(&mut self) {
        let count = self.insns.len();
        let mut target = vec![false; count + 1];
        for (index, insn) in self.insns.iter().enumerate() {
            for (operand, kind) in insn.a.iter().zip(insn.op.operands()) {
                if *kind == Operand::Jump {
                    target[*operand as usize] = true;
                }
            }
            // A `finally` block returns to the instruction after the one that entered it.
            if insn.op == Op::Gosub {
                target[index + 1] = true;
            }
        }
        for handler in &self.handlers {
            target[self.starts.binary_search(&handler.target).expect("a start")] = true;
        }
        let compare = |op: Op| {
            matches!(
                op,
                Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::StrictEq | Op::StrictNe
            )
        };
        let branch = |op: Op| matches!(op, Op::JumpIfTrue | Op::JumpIfFalse);
        for index in 0..count {
            let free = |n: usize| (1..=n).all(|k| index + k < count && !target[index + k]);
            let at = |k: usize| self.insns.get(index + k).copied();
            let (first, second, third) = (self.insns[index], at(1), at(2));
            let fused = match (first.op, second, third) {
                (op, Some(next), _)
                    if compare(op) && branch(next.op) && next.a[0] == first.a[0] =>
                {
                    (free(1)).then_some(Fused::CompareBranch)
                }
                (Op::LoadInt, Some(cmp), Some(next))
                    if compare(cmp.op)
                        && branch(next.op)
                        && cmp.a[2] == first.a[0]
                        && cmp.a[1] != first.a[0]
                        && next.a[0] == cmp.a[0] =>
                {
                    free(2).then_some(Fused::IntCompareBranch)
                }
                (Op::GetGlobal, Some(next), _)
                    if next.op == Op::GetElem
                        && next.a[1] == first.a[0]
                        && next.a[2] != first.a[0] =>
                {
                    free(1).then_some(Fused::GlobalElement)
                }
                (Op::LoadThis, Some(next), _)
                    if next.op == Op::GetField && next.a[1] == first.a[0] =>
                {
                    free(1).then_some(Fused::ThisField)
                }
                (Op::Move, Some(next), _) if next.op == Op::Move => {
                    free(1).then_some(Fused::MoveMove)
                }
                _ => None,
            };
            self.insns[index].fused = fused.unwrap_or(Fused::None);
        }
    }

    /// The index of the decoded instruction that starts at the byte `at`.
    pub(crate) fn index_of(&self, at: u32) -> usize {
        self.starts
            .binary_search(&at)
            .expect("an instruction's start")
    }

    /// Where in `bytes` the decoded instruction `index` starts; the end of the bytes past
    /// the last.
    pub(crate) fn start_of(&self, index: usize) -> u32 {
        self.starts
            .get(index)
            .copied()
            .unwrap_or(self.bytes.len() as u32)
    }

    /// The handler of an exception thrown by the instruction at `pc`.
    pub fn handler_at(&self, pc: u32) -> Option<Handler> {
        let covers = |handler: &&Handler| handler.start <= pc && pc < handler.end;
        self.handlers.iter().find(covers).copied()
    }

    /// The instruction at `pc`: the opcode, the operands, and where the next one starts.
    /// Signed operands are sign-extended.
    pub fn decode(&self, pc: usize) -> (Op, [u32; 6], usize) {
        let (mut at, mut width) = (pc, 1);
        let mut op = Op::from_byte(self.bytes[at]);
        if matches!(op, Op::Wide | Op::ExtraWide) {
            width = if op == Op::Wide { 2 } else { 4 };
            at += 1;
            op = Op::from_byte(self.bytes[at]);
        }
        at += 1;
        let mut operands = [0; 6];
        for (operand, kind) in operands.iter_mut().zip(op.operands()) {
            let unsigned = match width {
                1 => u32::from(self.bytes[at]),
                2 => u32::from(u16::from_le_bytes([self.bytes[at], self.bytes[at + 1]])),
                _ => u32::from_le_bytes(self.bytes[at..at + 4].try_into().expect("4 bytes")),
            };
            let shift = 32 - 8 * width as u32;
            *operand = match kind {
                Operand::Jump | Operand::Int => {
                    ((unsigned << shift).cast_signed() >> shift).cast_unsigned()
                }
                _ => unsigned,
            };
            at += width;
        }
        (op, operands, at)
    }
}

/// The instructions of `code` and of the functions nested in it, a line each: the offset,
/// the name, and the operands (`r3` a register, `#2` a feedback slot, `->40` a jump's
/// target, a constant as it reads).
pub fn disassemble(rt: &Runtime, code: &Code) -> String {
    let mut text = String::new();
    let text_of = |string: &JsString| String::from_utf16_lossy(&string.units().collect::<Vec<_>>());
    let _ = writeln!(
        text,
        "function {:?}: {} registers",
        text_of(&code.name),
        code.registers
    );
    let mut pc = 0;
    while pc < code.bytes.len() {
        let (op, operands, next) = code.decode(pc);
        let _ = write!(text, "{pc:5} {}", op.name());
        for (index, (operand, kind)) in operands.iter().zip(op.operands()).enumerate() {
            let separator = if index == 0 { " " } else { ", " };
            let _ = match kind {
                Operand::Reg => write!(text, "{separator}r{operand}"),
                Operand::Slot => write!(text, "{separator}#{operand}"),
                Operand::Jump => {
                    let target = pc as i64 + i64::from(operand.cast_signed());
                    write!(text, "{separator}->{target}")
                }
                Operand::Int => write!(text, "{separator}{}", operand.cast_signed()),
                Operand::Count => write!(text, "{separator}{operand}"),
                Operand::Const => match &code.constants[*operand as usize] {
                    Constant::Name(name) => write!(text, "{separator}{}", rt.describe(name.atom())),
                    Constant::Code(nested) => {
                        write!(text, "{separator}function {:?}", text_of(&nested.name))
                    }
                    Constant::Template(_, raw) => {
                        let raw: Vec<String> = raw.iter().map(text_of).collect();
                        write!(text, "{separator}template {raw:?}")
                    }
                    Constant::Value(value) => match JsString::from_value(value) {
                        Some(string) => write!(text, "{separator}{string:?}"),
                        None => write!(text, "{separator}{value:?}"),
                    },
                    Constant::Eval(scope) => {
                        write!(text, "{separator}eval scope of {}", scope.var_region)
                    }
                },
            };
        }
        text.push('\n');
        pc = next;
    }
    for handler in &code.handlers {
        let Handler {
            start,
            end,
            target,
            register,
        } = handler;
        let _ = writeln!(text, "      handler {start}..{end} ->{target} r{register}");
    }
    for constant in &code.constants {
        if let Constant::Code(nested) = constant {
            text.push('\n');
            text.push_str(&disassemble(rt, nested));
        }
    }
    text
}

/// A register, as the compiler names it: a number below [`LATE`] is the register itself,
/// one from it up a register placed after all those when the function is assembled.
pub(crate) type Reg = u32;

/// The first of the registers placed when the function is assembled.
pub(crate) const LATE: Reg = 1 << 30;

/// A place in the instructions a jump goes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Label(u32);

struct Inst {
    op: Op,
    /// A jump's operand is its label.
    operands: [u32; 6],
}

/// What makes two constants one entry of the pool.
#[derive(PartialEq, Eq, Hash)]
enum ConstantKey {
    /// A name, by its atom's id.
    Name(u32),
    String(JsString),
    /// A value that is not a string, by its bits.
    Bits(u64),
}

/// A function's instructions while they are compiled.
#[derive(Default)]
pub(crate) struct Builder {
    insts: Vec<Inst>,
    /// What runs before `insts`: emitted when the body turns out to need it.
    prologue: Vec<Inst>,
    /// The instruction each label stands before, once bound.
    labels: Vec<Option<u32>>,
    constants: Vec<Constant>,
    /// Where in `constants` each name, string and other value is.
    found: HashMap<ConstantKey, u32>,
    feedback: Vec<SlotKind>,
    /// The feedback slot of each call whose source names what it calls, with the name.
    callees: Vec<(u32, u32)>,
    handlers: Vec<(Label, Label, Label, Reg)>,
    /// The source offset of the instructions from the one numbered on.
    positions: Vec<(u32, u32)>,
    /// How many registers are in use, and the most that ever were.
    pub(crate) top: u32,
    most: u32,
    late: u32,
}

impl Builder {
    /// A register above those in use.
    pub(crate) fn register(&mut self) -> Reg {
        self.top += 1;
        self.most = self.most.max(self.top);
        self.top - 1
    }

    /// A register that stays in use to the function's end, whatever `top` is set back to.
    pub(crate) fn late_register(&mut self) -> Reg {
        self.late += 1;
        LATE + self.late - 1
    }

    /// Adds an instruction, and a feedback slot as its last operand when it names one.
    pub(crate) fn emit(&mut self, op: Op, operands: &[u32]) {
        let inst = self.inst(op, operands);
        self.insts.push(inst);
    }

    /// Adds an instruction that runs before the function's body.
    pub(crate) fn emit_first(&mut self, op: Op, operands: &[u32]) {
        let inst = self.inst(op, operands);
        self.prologue.push(inst);
    }

    fn inst(&mut self, op: Op, given: &[u32]) -> Inst {
        let mut operands = [0; 6];
        operands[..given.len()].copy_from_slice(given);
        let count = op.operands().len();
        if let Some(kind) = op.slot() {
            operands[count - 1] = self.feedback.len() as u32;
            self.feedback.push(kind);
            assert_eq!(given.len(), count - 1, "{}", op.name());
        } else {
            assert_eq!(given.len(), count, "{}", op.name());
        }
        Inst { op, operands }
    }

    /// Records that the call just emitted calls what the source names with the constant
    /// `name`: what an error says is not a function.
    pub(crate) fn name_callee(&mut self, name: u32) {
        self.callees.push((self.feedback.len() as u32 - 1, name));
    }

    /// How many instructions the body has so far.
    pub(crate) fn len(&self) -> usize {
        self.insts.len()
    }

    /// Takes the instruction numbered `index` out of the body.
    pub(crate) fn drop_inst(&mut self, index: usize) {
        self.insts[index].op = Op::Nop;
    }

    /// A label to bind and to jump to.
    pub(crate) fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() as u32 - 1)
    }

    /// Binds `label` before the next instruction.
    pub(crate) fn bind(&mut self, label: Label) {
        self.labels[label.0 as usize] = Some(self.insts.len() as u32);
    }

    /// A jump's operand.
    pub(crate) fn to(label: Label) -> u32 {
        label.0
    }

    /// The instructions from `start` up to `end` hand an exception to `target` in
    /// `register`. An inner range is added before the ranges around it.
    pub(crate) fn handler(&mut self, start: Label, end: Label, target: Label, register: Reg) {
        self.handlers.push((start, end, target, register));
    }

    /// The instructions from here on come from the source at `offset`.
    pub(crate) fn position(&mut self, offset: u32) {
        let at = self.insts.len() as u32;
        match self.positions.last_mut() {
            Some(last) if last.0 == at => last.1 = offset,
            Some(last) if last.1 == offset => {}
            _ => self.positions.push((at, offset)),
        }
    }

    /// The index of a constant, added to the pool unless an equal one is there: the same
    /// name, the same string, or the same bits of another value.
    pub(crate) fn constant(&mut self, constant: Constant) -> u32 {
        let key = match &constant {
            Constant::Name(name) => ConstantKey::Name(name.atom().id()),
            Constant::Value(value) => match JsString::from_value(value) {
                Some(string) => ConstantKey::String(string),
                None => ConstantKey::Bits(value.bits()),
            },
            Constant::Code(_) | Constant::Template(..) | Constant::Eval(_) => {
                self.constants.push(constant);
                return self.constants.len() as u32 - 1;
            }
        };
        let next = self.constants.len() as u32;
        let index = *self.found.entry(key).or_insert(next);
        if index == next {
            self.constants.push(constant);
        }
        index
    }

    /// The bytes, the tables and the frame's size of the finished function, whose source
    /// starts at the offset `start`.
    pub(crate) fn assemble(self, start: u32) -> Assembled {
        let Builder {
            insts,
            prologue,
            labels,
            handlers,
            positions,
            most,
            late,
            ..
        } = self;
        let shift = prologue.len() as u32;
        let mut insts: Vec<Inst> = prologue.into_iter().chain(insts).collect();
        let register = |named: Reg| {
            if named >= LATE {
                most + (named - LATE)
            } else {
                named
            }
        };
        for inst in &mut insts {
            for (operand, kind) in inst.operands.iter_mut().zip(inst.op.operands()) {
                if *kind == Operand::Reg {
                    *operand = register(*operand);
                }
            }
        }
        let target =
            |label: u32| (labels[label as usize].expect("a label is bound") + shift) as usize;

        // An instruction's width depends on how far its jump goes, which depends on the
        // widths: they start at a byte and grow until none has to.
        let size = |inst: &Inst, width: usize| match inst.op {
            Op::Nop => 0,
            op => usize::from(width > 1) + 1 + width * op.operands().len(),
        };
        let mut widths = vec![1_usize; insts.len()];
        let starts = loop {
            let mut starts = Vec::with_capacity(insts.len() + 1);
            let mut at = 0;
            for (inst, width) in insts.iter().zip(&widths) {
                starts.push(at);
                at += size(inst, *width);
            }
            starts.push(at);
            let mut grew = false;
            for (index, inst) in insts.iter().enumerate() {
                let mut needed = 1;
                for (operand, kind) in inst.operands.iter().zip(inst.op.operands()) {
                    let signed = match kind {
                        Operand::Jump => {
                            Some(starts[target(*operand)] as i64 - starts[index] as i64)
                        }
                        Operand::Int => Some(i64::from(operand.cast_signed())),
                        _ => None,
                    };
                    let fits = |bits: u32| match signed {
                        Some(value) => value >= -(1 << (bits - 1)) && value < 1 << (bits - 1),
                        None => u64::from(*operand) < 1 << bits,
                    };
                    needed = needed.max(if fits(8) {
                        1
                    } else if fits(16) {
                        2
                    } else {
                        4
                    });
                }
                if needed > widths[index] {
                    widths[index] = needed;
                    grew = true;
                }
            }
            if !grew {
                break starts;
            }
        };

        let mut bytes = Vec::with_capacity(starts[insts.len()]);
        for (index, inst) in insts.iter().enumerate() {
            if inst.op == Op::Nop {
                continue;
            }
            let width = widths[index];
            match width {
                1 => {}
                2 => bytes.push(Op::Wide as u8),
                _ => bytes.push(Op::ExtraWide as u8),
            }
            bytes.push(inst.op as u8);
            for (operand, kind) in inst.operands.iter().zip(inst.op.operands()) {
                let value = match kind {
                    Operand::Jump => {
                        (starts[target(*operand)] as i64 - starts[index] as i64) as u32
                    }
                    _ => *operand,
                };
                bytes.extend_from_slice(&value.to_le_bytes()[..width]);
            }
        }

        let at = |label: Label| starts[target(label.0)] as u32;
        let handlers = handlers
            .into_iter()
            .map(|(from, to, handler, exception)| Handler {
                start: at(from),
                end: at(to),
                target: at(handler),
                register: register(exception),
            });
        let mut encoded = Vec::new();
        let mut number = |mut value: u32| loop {
            let byte = (value & 0x7F) as u8;
            value >>= 7;
            encoded.push(byte | if value == 0 { 0 } else { 0x80 });
            if value == 0 {
                break;
            }
        };
        let (mut last_pc, mut last_offset) = (0, start);
        for (inst, offset) in positions {
            let pc = starts[(inst + shift) as usize] as u32;
            let moved = offset.wrapping_sub(last_offset).cast_signed();
            number(pc - last_pc);
            number(((moved << 1) ^ (moved >> 31)).cast_unsigned());
            (last_pc, last_offset) = (pc, offset);
        }
        let mut constants = self.constants;
        for constant in &mut constants {
            if let Constant::Eval(scope) = constant {
                scope.late = most;
            }
        }
        Assembled {
            bytes: bytes.into(),
            registers: most + late,
            handlers: handlers.collect(),
            positions: encoded.into(),
            feedback: self.feedback.into(),
            callees: self.callees.into(),
            constants: constants.into(),
        }
    }
}

/// What [`Builder::assemble`] gives.
pub(crate) struct Assembled {
    pub(crate) bytes: Box<[u8]>,
    pub(crate) registers: u32,
    pub(crate) handlers: Box<[Handler]>,
    pub(crate) positions: Box<[u8]>,
    pub(crate) feedback: Box<[SlotKind]>,
    pub(crate) callees: Box<[(u32, u32)]>,
    pub(crate) constants: Box<[Constant]>,
}
