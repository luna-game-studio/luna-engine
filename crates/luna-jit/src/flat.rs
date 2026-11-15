//! The flat form both lowerings generate code from: functions of typed scalar locals,
//! expression trees without effects, and statements with structured control flow, as
//! WebAssembly has them. Records are bytes behind a pointer; everything JavaScript-specific is
//! a call of a runtime function. Locals start at zero. A tree's operands are evaluated left to
//! right.

/// A scalar's type. A pointer is `I64` natively and `I32` in WebAssembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum T {
    I32,
    I64,
    F32,
    F64,
}

/// What a load reads and a store writes; a load of less than 32 bits gives an `I32`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mem {
    U8,
    I8,
    U16,
    I16,
    I32,
    I64,
    F32,
    F64,
}

impl Mem {
    pub fn bytes(self) -> u32 {
        match self {
            Mem::U8 | Mem::I8 => 1,
            Mem::U16 | Mem::I16 => 2,
            Mem::I32 | Mem::F32 => 4,
            Mem::I64 | Mem::F64 => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Un {
    /// Whether an `I32` is 0.
    Eqz,
    /// The leading zero bits of an `I32`.
    Clz,
    /// An `I32` as an `I64`, unsigned.
    Extend,
    F64FromI32,
    F64FromU32,
    F64FromU64,
    F64FromF32,
    F32FromF64,
    /// Of an `F64`.
    Neg,
    Abs,
    Sqrt,
    Floor,
    Ceil,
    Trunc,
}

/// An operation on two operands of one type. Comparisons give an `I32`, 0 or 1; `Lt` to `Ge`
/// compare integers as signed, the `U` ones as unsigned. `Div` is of floats only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    And,
    Or,
    Xor,
    Shl,
    ShrS,
    ShrU,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LtU,
    LeU,
    GtU,
    GeU,
}

/// An expression: no calls and no stores, so evaluating it changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum X {
    I32(i32),
    I64(i64),
    /// A float's bits.
    F32(u32),
    F64(u64),
    Local(u32),
    Un(Un, Box<X>),
    /// The operands' type, then the operands.
    Bin(Bin, T, Box<X>, Box<X>),
    /// What is at the address plus the offset.
    Load(Mem, Box<X>, u32),
    /// The second operand if the first is not 0, else the third; both are evaluated.
    Select(Box<X>, Box<X>, Box<X>),
}

impl X {
    pub fn un(op: Un, a: X) -> X {
        X::Un(op, Box::new(a))
    }

    pub fn bin(op: Bin, t: T, a: X, b: X) -> X {
        X::Bin(op, t, Box::new(a), Box::new(b))
    }

    pub fn load(m: Mem, at: X, offset: u32) -> X {
        X::Load(m, Box::new(at), offset)
    }

    pub fn f64(v: f64) -> X {
        X::F64(v.to_bits())
    }

    /// Whether evaluating it twice costs nothing: a constant or a local.
    pub fn is_simple(&self) -> bool {
        matches!(
            self,
            X::I32(_) | X::I64(_) | X::F32(_) | X::F64(_) | X::Local(_)
        )
    }
}

/// What a call calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    /// A runtime function, by its index in [`crate::rt::RT`].
    Rt(usize),
    /// A function of the module, by its index.
    Fn(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum St {
    Set(u32, X),
    /// Stores the value at the address plus the offset.
    Store(Mem, X, u32, X),
    Call {
        dst: Option<u32>,
        f: Callee,
        args: Vec<X>,
    },
    /// Returns (zero, when the function returns a value) if the call before it faulted.
    Check,
    If(X, Vec<St>, Vec<St>),
    /// A `Br` to its label leaves the block.
    Block(u32, Vec<St>),
    /// A `Br` to its label starts the body again; running off its end leaves the loop.
    Loop(u32, Vec<St>),
    Br(u32),
    /// Returns the value, or zero when the function returns a value and none is given.
    Return(Option<X>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    /// The parameters are the first locals.
    pub params: usize,
    pub locals: Vec<T>,
    pub result: Option<T>,
    pub body: Vec<St>,
}

/// How a function is entered from the host.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The function with the entry signature (the call, its frame, its capture record, its
    /// encoded arguments, where its encoded result goes); none for a helper that takes or
    /// returns a record, which only generated code calls.
    pub func: Option<usize>,
    pub system: bool,
    /// The bytes of its encoded arguments, of its encoded result, of the frame its calls
    /// need, and of its capture record.
    pub args: u32,
    pub out: u32,
    /// Whether its result holds an array: then it has no fixed size, and is written through
    /// the runtime's writer.
    pub dynamic: bool,
    pub frame: u32,
    pub captures: u32,
    /// The fault site of reading its captures.
    pub site: u32,
}

/// A module's typed functions in the flat form.
#[derive(Clone, Debug, PartialEq)]
pub struct Lowered {
    /// The typed functions in the order of their ids, then the entry wrappers.
    pub funcs: Vec<Func>,
    /// Per typed function.
    pub entries: Vec<Entry>,
    /// The texts of thrown messages, which generated code names by index.
    pub texts: Vec<String>,
    /// The typed functions the tier does not lower, each with why: their interpreted bodies
    /// run.
    pub refused: Vec<(usize, String)>,
}
