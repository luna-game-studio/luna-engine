//! The syntax tree, with oxc's names for JavaScript's nodes. Parentheses are kept as
//! [`ParenthesizedExpression`]; an assignment to a call, which sloppy code may write, is a
//! [`SimpleAssignmentTarget::CallExpression`]. Strings and templates keep their raw text
//! and cook it on demand. Where oxc's enums inherit another's variants and offer a view of
//! them as the other type (`to_expression`), the variants are nested here under one of the
//! other type's name, since a tree without `unsafe` cannot reinterpret one enum as another.

use std::cell::Cell;

use super::arena::{Box, Vec};
use super::lexer::{Cooked, cook_string, cook_template};
use super::scope::{ReferenceId, ScopeId, SymbolId};
use super::source::{LineColumn, position};

pub use super::lexer::NumberBase;

/// Where a node is: byte offsets into the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(start: u32, end: u32) -> Span {
        Span { start, end }
    }
}

/// What has a span.
pub trait GetSpan {
    fn span(&self) -> Span;
}

macro_rules! spanned {
    ($($name:ident),* $(,)?) => {
        $(impl GetSpan for $name<'_> {
            fn span(&self) -> Span {
                self.span
            }
        })*
    };
}

macro_rules! spanned_static {
    ($($name:ident),* $(,)?) => {
        $(impl GetSpan for $name {
            fn span(&self) -> Span {
                self.span
            }
        })*
    };
}

macro_rules! enum_span {
    ($name:ident { $($variant:ident),* $(,)? }) => {
        impl GetSpan for $name<'_> {
            fn span(&self) -> Span {
                match self {
                    $($name::$variant(it) => it.span(),)*
                }
            }
        }
    };
}

pub mod operator {
    //! Operators, with oxc's names.

    #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
    pub enum AssignmentOperator {
        Assign,
        Addition,
        Subtraction,
        Multiplication,
        Division,
        Remainder,
        Exponential,
        ShiftLeft,
        ShiftRight,
        ShiftRightZeroFill,
        BitwiseOR,
        BitwiseXOR,
        BitwiseAnd,
        LogicalOr,
        LogicalAnd,
        LogicalNullish,
    }

    impl AssignmentOperator {
        pub fn is_assign(self) -> bool {
            self == AssignmentOperator::Assign
        }

        pub fn is_logical(self) -> bool {
            self.to_logical_operator().is_some()
        }

        pub fn to_logical_operator(self) -> Option<LogicalOperator> {
            match self {
                AssignmentOperator::LogicalOr => Some(LogicalOperator::Or),
                AssignmentOperator::LogicalAnd => Some(LogicalOperator::And),
                AssignmentOperator::LogicalNullish => Some(LogicalOperator::Coalesce),
                _ => None,
            }
        }

        pub fn to_binary_operator(self) -> Option<BinaryOperator> {
            Some(match self {
                AssignmentOperator::Addition => BinaryOperator::Addition,
                AssignmentOperator::Subtraction => BinaryOperator::Subtraction,
                AssignmentOperator::Multiplication => BinaryOperator::Multiplication,
                AssignmentOperator::Division => BinaryOperator::Division,
                AssignmentOperator::Remainder => BinaryOperator::Remainder,
                AssignmentOperator::Exponential => BinaryOperator::Exponential,
                AssignmentOperator::ShiftLeft => BinaryOperator::ShiftLeft,
                AssignmentOperator::ShiftRight => BinaryOperator::ShiftRight,
                AssignmentOperator::ShiftRightZeroFill => BinaryOperator::ShiftRightZeroFill,
                AssignmentOperator::BitwiseOR => BinaryOperator::BitwiseOR,
                AssignmentOperator::BitwiseXOR => BinaryOperator::BitwiseXOR,
                AssignmentOperator::BitwiseAnd => BinaryOperator::BitwiseAnd,
                _ => return None,
            })
        }

        pub fn as_str(self) -> &'static str {
            match self {
                AssignmentOperator::Assign => "=",
                AssignmentOperator::LogicalOr => "||=",
                AssignmentOperator::LogicalAnd => "&&=",
                AssignmentOperator::LogicalNullish => "??=",
                other => match other.to_binary_operator() {
                    Some(BinaryOperator::Addition) => "+=",
                    Some(BinaryOperator::Subtraction) => "-=",
                    Some(BinaryOperator::Multiplication) => "*=",
                    Some(BinaryOperator::Division) => "/=",
                    Some(BinaryOperator::Remainder) => "%=",
                    Some(BinaryOperator::Exponential) => "**=",
                    Some(BinaryOperator::ShiftLeft) => "<<=",
                    Some(BinaryOperator::ShiftRight) => ">>=",
                    Some(BinaryOperator::ShiftRightZeroFill) => ">>>=",
                    Some(BinaryOperator::BitwiseOR) => "|=",
                    Some(BinaryOperator::BitwiseXOR) => "^=",
                    _ => "&=",
                },
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
    pub enum BinaryOperator {
        Equality,
        Inequality,
        StrictEquality,
        StrictInequality,
        LessThan,
        LessEqualThan,
        GreaterThan,
        GreaterEqualThan,
        Addition,
        Subtraction,
        Multiplication,
        Division,
        Remainder,
        Exponential,
        ShiftLeft,
        ShiftRight,
        ShiftRightZeroFill,
        BitwiseOR,
        BitwiseXOR,
        BitwiseAnd,
        In,
        Instanceof,
    }

    impl BinaryOperator {
        pub fn as_str(self) -> &'static str {
            match self {
                BinaryOperator::Equality => "==",
                BinaryOperator::Inequality => "!=",
                BinaryOperator::StrictEquality => "===",
                BinaryOperator::StrictInequality => "!==",
                BinaryOperator::LessThan => "<",
                BinaryOperator::LessEqualThan => "<=",
                BinaryOperator::GreaterThan => ">",
                BinaryOperator::GreaterEqualThan => ">=",
                BinaryOperator::Addition => "+",
                BinaryOperator::Subtraction => "-",
                BinaryOperator::Multiplication => "*",
                BinaryOperator::Division => "/",
                BinaryOperator::Remainder => "%",
                BinaryOperator::Exponential => "**",
                BinaryOperator::ShiftLeft => "<<",
                BinaryOperator::ShiftRight => ">>",
                BinaryOperator::ShiftRightZeroFill => ">>>",
                BinaryOperator::BitwiseOR => "|",
                BinaryOperator::BitwiseXOR => "^",
                BinaryOperator::BitwiseAnd => "&",
                BinaryOperator::In => "in",
                BinaryOperator::Instanceof => "instanceof",
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
    pub enum LogicalOperator {
        Or,
        And,
        Coalesce,
    }

    impl LogicalOperator {
        pub fn as_str(self) -> &'static str {
            match self {
                LogicalOperator::Or => "||",
                LogicalOperator::And => "&&",
                LogicalOperator::Coalesce => "??",
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
    pub enum UnaryOperator {
        UnaryPlus,
        UnaryNegation,
        LogicalNot,
        BitwiseNot,
        Typeof,
        Void,
        Delete,
    }

    impl UnaryOperator {
        pub fn as_str(self) -> &'static str {
            match self {
                UnaryOperator::UnaryPlus => "+",
                UnaryOperator::UnaryNegation => "-",
                UnaryOperator::LogicalNot => "!",
                UnaryOperator::BitwiseNot => "~",
                UnaryOperator::Typeof => "typeof",
                UnaryOperator::Void => "void",
                UnaryOperator::Delete => "delete",
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
    pub enum UpdateOperator {
        Increment,
        Decrement,
    }

    impl UpdateOperator {
        pub fn as_str(self) -> &'static str {
            match self {
                UpdateOperator::Increment => "++",
                UpdateOperator::Decrement => "--",
            }
        }
    }
}

pub use operator::*;

/// A whole text.
#[derive(Debug)]
pub struct Program<'a> {
    pub span: Span,
    /// The text, WTF-8.
    pub source_text: &'a [u8],
    /// Where the lines after the first start.
    pub lines: Vec<'a, u32>,
    /// Whether the text is a module.
    pub module: bool,
    pub hashbang: Option<Hashbang<'a>>,
    pub directives: Vec<'a, Directive<'a>>,
    pub body: Vec<'a, Statement<'a>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

impl Program<'_> {
    /// The line and the column of `offset`.
    pub fn position(&self, offset: u32) -> LineColumn {
        position(self.source_text, &self.lines, offset)
    }

    /// The text from `span`'s start to its end, WTF-8.
    pub fn slice(&self, span: Span) -> &[u8] {
        &self.source_text[span.start as usize..span.end as usize]
    }
}

#[derive(Debug)]
pub struct Hashbang<'a> {
    pub span: Span,
    pub value: &'a [u8],
}

#[derive(Debug)]
pub struct Directive<'a> {
    pub span: Span,
    pub expression: StringLiteral<'a>,
    /// The directive's text between its quotes, as written.
    pub directive: &'a [u8],
}

// Literals.

#[derive(Debug)]
pub struct BooleanLiteral {
    pub span: Span,
    pub value: bool,
}

#[derive(Debug)]
pub struct NullLiteral {
    pub span: Span,
}

#[derive(Debug)]
pub struct NumericLiteral<'a> {
    pub span: Span,
    pub value: f64,
    pub raw: &'a str,
    pub base: NumberBase,
}

#[derive(Debug)]
pub struct BigIntLiteral<'a> {
    pub span: Span,
    /// The literal as written, with its `n`.
    pub raw: &'a str,
    pub base: NumberBase,
}

#[derive(Debug)]
pub struct StringLiteral<'a> {
    pub span: Span,
    /// The text between the quotes, WTF-8, as written.
    pub raw: &'a [u8],
}

impl<'a> StringLiteral<'a> {
    /// The string's value.
    pub fn value(&self) -> Cooked<'a> {
        cook_string(self.raw)
    }
}

#[derive(Debug)]
pub struct RegExpLiteral<'a> {
    pub span: Span,
    /// The pattern between the slashes, WTF-8, as written.
    pub pattern: &'a [u8],
    pub flags: &'a str,
}

#[derive(Debug)]
pub struct TemplateLiteral<'a> {
    pub span: Span,
    pub quasis: Vec<'a, TemplateElement<'a>>,
    pub expressions: Vec<'a, Expression<'a>>,
}

#[derive(Debug)]
pub struct TemplateElement<'a> {
    pub span: Span,
    /// The part's text, without the `` ` ``, `}` or `${` around it, WTF-8, as written.
    pub raw: &'a [u8],
    pub tail: bool,
    /// Every escape in the part is valid; a tagged template's part may have one that is not.
    pub cooks: bool,
}

impl<'a> TemplateElement<'a> {
    /// The cooked value, `None` when an escape is not valid.
    pub fn cooked(&self) -> Option<Cooked<'a>> {
        match self.cooks {
            true => cook_template(self.raw).0,
            false => None,
        }
    }

    /// The raw value: the text with each line terminator sequence read as a line feed.
    pub fn raw_value(&self) -> Cooked<'a> {
        cook_template(self.raw).1
    }
}

// Identifiers.

#[derive(Debug)]
pub struct IdentifierName<'a> {
    pub span: Span,
    pub name: &'a str,
}

#[derive(Debug)]
pub struct IdentifierReference<'a> {
    pub span: Span,
    pub name: &'a str,
    pub reference_id: Cell<Option<ReferenceId>>,
}

impl IdentifierReference<'_> {
    pub fn reference_id(&self) -> ReferenceId {
        self.reference_id
            .get()
            .expect("the parser records every reference")
    }
}

#[derive(Debug)]
pub struct BindingIdentifier<'a> {
    pub span: Span,
    pub name: &'a str,
    pub symbol_id: Cell<Option<SymbolId>>,
}

impl BindingIdentifier<'_> {
    pub fn symbol_id(&self) -> SymbolId {
        self.symbol_id
            .get()
            .expect("the parser declares every binding")
    }
}

#[derive(Debug)]
pub struct LabelIdentifier<'a> {
    pub span: Span,
    pub name: &'a str,
}

#[derive(Debug)]
pub struct PrivateIdentifier<'a> {
    pub span: Span,
    /// The name without its `#`.
    pub name: &'a str,
}

// Expressions.

#[derive(Debug)]
pub enum Expression<'a> {
    BooleanLiteral(Box<'a, BooleanLiteral>),
    NullLiteral(Box<'a, NullLiteral>),
    NumericLiteral(Box<'a, NumericLiteral<'a>>),
    BigIntLiteral(Box<'a, BigIntLiteral<'a>>),
    RegExpLiteral(Box<'a, RegExpLiteral<'a>>),
    StringLiteral(Box<'a, StringLiteral<'a>>),
    TemplateLiteral(Box<'a, TemplateLiteral<'a>>),
    Identifier(Box<'a, IdentifierReference<'a>>),
    Super(Box<'a, Super>),
    ArrayExpression(Box<'a, ArrayExpression<'a>>),
    ArrowFunctionExpression(Box<'a, ArrowFunctionExpression<'a>>),
    AssignmentExpression(Box<'a, AssignmentExpression<'a>>),
    AwaitExpression(Box<'a, AwaitExpression<'a>>),
    BinaryExpression(Box<'a, BinaryExpression<'a>>),
    CallExpression(Box<'a, CallExpression<'a>>),
    ChainExpression(Box<'a, ChainExpression<'a>>),
    ClassExpression(Box<'a, Class<'a>>),
    ConditionalExpression(Box<'a, ConditionalExpression<'a>>),
    FunctionExpression(Box<'a, Function<'a>>),
    ImportExpression(Box<'a, ImportExpression<'a>>),
    LogicalExpression(Box<'a, LogicalExpression<'a>>),
    NewExpression(Box<'a, NewExpression<'a>>),
    ObjectExpression(Box<'a, ObjectExpression<'a>>),
    ParenthesizedExpression(Box<'a, ParenthesizedExpression<'a>>),
    SequenceExpression(Box<'a, SequenceExpression<'a>>),
    TaggedTemplateExpression(Box<'a, TaggedTemplateExpression<'a>>),
    ThisExpression(Box<'a, ThisExpression>),
    UnaryExpression(Box<'a, UnaryExpression<'a>>),
    UpdateExpression(Box<'a, UpdateExpression<'a>>),
    YieldExpression(Box<'a, YieldExpression<'a>>),
    PrivateInExpression(Box<'a, PrivateInExpression<'a>>),
    ImportMeta(Box<'a, ImportMeta>),
    NewTarget(Box<'a, NewTarget>),
    ComputedMemberExpression(Box<'a, ComputedMemberExpression<'a>>),
    StaticMemberExpression(Box<'a, StaticMemberExpression<'a>>),
    PrivateFieldExpression(Box<'a, PrivateFieldExpression<'a>>),
}

enum_span!(Expression {
    BooleanLiteral,
    NullLiteral,
    NumericLiteral,
    BigIntLiteral,
    RegExpLiteral,
    StringLiteral,
    TemplateLiteral,
    Identifier,
    Super,
    ArrayExpression,
    ArrowFunctionExpression,
    AssignmentExpression,
    AwaitExpression,
    BinaryExpression,
    CallExpression,
    ChainExpression,
    ClassExpression,
    ConditionalExpression,
    FunctionExpression,
    ImportExpression,
    LogicalExpression,
    NewExpression,
    ObjectExpression,
    ParenthesizedExpression,
    SequenceExpression,
    TaggedTemplateExpression,
    ThisExpression,
    UnaryExpression,
    UpdateExpression,
    YieldExpression,
    PrivateInExpression,
    ImportMeta,
    NewTarget,
    ComputedMemberExpression,
    StaticMemberExpression,
    PrivateFieldExpression,
});

/// A member expression of the tree, seen as one of three kinds.
#[derive(Clone, Copy, Debug)]
pub enum MemberExpression<'r, 'a> {
    ComputedMemberExpression(&'r ComputedMemberExpression<'a>),
    StaticMemberExpression(&'r StaticMemberExpression<'a>),
    PrivateFieldExpression(&'r PrivateFieldExpression<'a>),
}

impl<'r, 'a> MemberExpression<'r, 'a> {
    pub fn object(&self) -> &'r Expression<'a> {
        match self {
            MemberExpression::ComputedMemberExpression(it) => &it.object,
            MemberExpression::StaticMemberExpression(it) => &it.object,
            MemberExpression::PrivateFieldExpression(it) => &it.object,
        }
    }

    pub fn optional(&self) -> bool {
        match self {
            MemberExpression::ComputedMemberExpression(it) => it.optional,
            MemberExpression::StaticMemberExpression(it) => it.optional,
            MemberExpression::PrivateFieldExpression(it) => it.optional,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            MemberExpression::ComputedMemberExpression(it) => it.span,
            MemberExpression::StaticMemberExpression(it) => it.span,
            MemberExpression::PrivateFieldExpression(it) => it.span,
        }
    }
}

impl<'a> Expression<'a> {
    /// The expression inside any parentheses around it.
    pub fn without_parentheses(&self) -> &Expression<'a> {
        let mut expression = self;
        while let Expression::ParenthesizedExpression(inner) = expression {
            expression = &inner.expression;
        }
        expression
    }

    /// The expression as a member expression, if it is one.
    pub fn as_member_expression(&self) -> Option<MemberExpression<'_, 'a>> {
        match self {
            Expression::ComputedMemberExpression(it) => {
                Some(MemberExpression::ComputedMemberExpression(it))
            }
            Expression::StaticMemberExpression(it) => {
                Some(MemberExpression::StaticMemberExpression(it))
            }
            Expression::PrivateFieldExpression(it) => {
                Some(MemberExpression::PrivateFieldExpression(it))
            }
            _ => None,
        }
    }

    pub fn is_member_expression(&self) -> bool {
        self.as_member_expression().is_some()
    }

    pub fn is_super(&self) -> bool {
        matches!(self, Expression::Super(_))
    }

    /// Whether this is a function or a class without a name, or an arrow, which an
    /// assignment names.
    pub fn is_anonymous_function_definition(&self) -> bool {
        match self.without_parentheses() {
            Expression::ArrowFunctionExpression(_) => true,
            Expression::FunctionExpression(function) => function.id.is_none(),
            Expression::ClassExpression(class) => class.id.is_none(),
            _ => false,
        }
    }
}

#[derive(Debug)]
pub struct Super {
    pub span: Span,
}

#[derive(Debug)]
pub struct ThisExpression {
    pub span: Span,
}

#[derive(Debug)]
pub struct ImportMeta {
    pub span: Span,
}

#[derive(Debug)]
pub struct NewTarget {
    pub span: Span,
}

#[derive(Debug)]
pub struct Elision {
    pub span: Span,
}

spanned_static!(
    BooleanLiteral,
    NullLiteral,
    Super,
    ThisExpression,
    ImportMeta,
    NewTarget,
    Elision,
    EmptyStatement,
    DebuggerStatement
);

#[derive(Debug)]
pub struct ArrayExpression<'a> {
    pub span: Span,
    pub elements: Vec<'a, ArrayExpressionElement<'a>>,
}

#[derive(Debug)]
pub enum ArrayExpressionElement<'a> {
    SpreadElement(Box<'a, SpreadElement<'a>>),
    Elision(Elision),
    Expression(Expression<'a>),
}

impl<'a> ArrayExpressionElement<'a> {
    pub fn as_expression(&self) -> Option<&Expression<'a>> {
        match self {
            ArrayExpressionElement::Expression(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_expression(&self) -> &Expression<'a> {
        self.as_expression().expect("an expression")
    }
}

enum_span!(ArrayExpressionElement {
    SpreadElement,
    Elision,
    Expression
});

#[derive(Debug)]
pub struct ObjectExpression<'a> {
    pub span: Span,
    pub properties: Vec<'a, ObjectPropertyKind<'a>>,
}

#[derive(Debug)]
pub enum ObjectPropertyKind<'a> {
    ObjectProperty(Box<'a, ObjectProperty<'a>>),
    SpreadProperty(Box<'a, SpreadElement<'a>>),
}

enum_span!(ObjectPropertyKind {
    ObjectProperty,
    SpreadProperty
});

#[derive(Debug)]
pub struct ObjectProperty<'a> {
    pub span: Span,
    pub kind: PropertyKind,
    pub key: PropertyKey<'a>,
    pub value: Expression<'a>,
    pub method: bool,
    pub shorthand: bool,
    pub computed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PropertyKind {
    Init,
    Get,
    Set,
}

#[derive(Debug)]
pub enum PropertyKey<'a> {
    StaticIdentifier(Box<'a, IdentifierName<'a>>),
    PrivateIdentifier(Box<'a, PrivateIdentifier<'a>>),
    Expression(Expression<'a>),
}

impl<'a> PropertyKey<'a> {
    pub fn as_expression(&self) -> Option<&Expression<'a>> {
        match self {
            PropertyKey::Expression(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_expression(&self) -> &Expression<'a> {
        self.as_expression().expect("an expression")
    }

    /// The key's name when it is an identifier or a string without lone surrogates; a
    /// private name's without its `#`.
    pub fn static_name(&self) -> Option<std::borrow::Cow<'a, str>> {
        match self {
            PropertyKey::StaticIdentifier(it) => Some(it.name.into()),
            PropertyKey::PrivateIdentifier(it) => Some(it.name.into()),
            PropertyKey::Expression(Expression::StringLiteral(it)) => match it.value() {
                Cooked::Utf8(text) => Some(text),
                Cooked::Units(_) => None,
            },
            _ => None,
        }
    }
}

enum_span!(PropertyKey {
    StaticIdentifier,
    PrivateIdentifier,
    Expression
});

#[derive(Debug)]
pub struct TaggedTemplateExpression<'a> {
    pub span: Span,
    pub tag: Expression<'a>,
    pub quasi: TemplateLiteral<'a>,
}

#[derive(Debug)]
pub struct ComputedMemberExpression<'a> {
    pub span: Span,
    pub object: Expression<'a>,
    pub expression: Expression<'a>,
    pub optional: bool,
}

#[derive(Debug)]
pub struct StaticMemberExpression<'a> {
    pub span: Span,
    pub object: Expression<'a>,
    pub property: IdentifierName<'a>,
    pub optional: bool,
}

#[derive(Debug)]
pub struct PrivateFieldExpression<'a> {
    pub span: Span,
    pub object: Expression<'a>,
    pub field: PrivateIdentifier<'a>,
    pub optional: bool,
}

#[derive(Debug)]
pub struct CallExpression<'a> {
    pub span: Span,
    pub callee: Expression<'a>,
    pub arguments: Vec<'a, Argument<'a>>,
    pub optional: bool,
}

#[derive(Debug)]
pub struct NewExpression<'a> {
    pub span: Span,
    pub callee: Expression<'a>,
    pub arguments: Vec<'a, Argument<'a>>,
}

#[derive(Debug)]
pub struct SpreadElement<'a> {
    pub span: Span,
    pub argument: Expression<'a>,
}

#[derive(Debug)]
pub enum Argument<'a> {
    SpreadElement(Box<'a, SpreadElement<'a>>),
    Expression(Expression<'a>),
}

impl<'a> Argument<'a> {
    pub fn is_spread(&self) -> bool {
        matches!(self, Argument::SpreadElement(_))
    }

    pub fn as_expression(&self) -> Option<&Expression<'a>> {
        match self {
            Argument::Expression(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_expression(&self) -> &Expression<'a> {
        self.as_expression().expect("an expression")
    }
}

enum_span!(Argument {
    SpreadElement,
    Expression
});

#[derive(Debug)]
pub struct UpdateExpression<'a> {
    pub span: Span,
    pub operator: UpdateOperator,
    pub prefix: bool,
    pub argument: SimpleAssignmentTarget<'a>,
}

#[derive(Debug)]
pub struct UnaryExpression<'a> {
    pub span: Span,
    pub operator: UnaryOperator,
    pub argument: Expression<'a>,
}

#[derive(Debug)]
pub struct BinaryExpression<'a> {
    pub span: Span,
    pub left: Expression<'a>,
    pub operator: BinaryOperator,
    pub right: Expression<'a>,
}

#[derive(Debug)]
pub struct PrivateInExpression<'a> {
    pub span: Span,
    pub left: PrivateIdentifier<'a>,
    pub right: Expression<'a>,
}

#[derive(Debug)]
pub struct LogicalExpression<'a> {
    pub span: Span,
    pub left: Expression<'a>,
    pub operator: LogicalOperator,
    pub right: Expression<'a>,
}

#[derive(Debug)]
pub struct ConditionalExpression<'a> {
    pub span: Span,
    pub test: Expression<'a>,
    pub consequent: Expression<'a>,
    pub alternate: Expression<'a>,
}

#[derive(Debug)]
pub struct AssignmentExpression<'a> {
    pub span: Span,
    pub operator: AssignmentOperator,
    pub left: AssignmentTarget<'a>,
    pub right: Expression<'a>,
}

/// What an assignment, `for…in`, `for…of` or a destructuring assigns to.
#[derive(Debug)]
pub enum AssignmentTarget<'a> {
    AssignmentTargetIdentifier(Box<'a, IdentifierReference<'a>>),
    ComputedMemberExpression(Box<'a, ComputedMemberExpression<'a>>),
    StaticMemberExpression(Box<'a, StaticMemberExpression<'a>>),
    PrivateFieldExpression(Box<'a, PrivateFieldExpression<'a>>),
    /// Annex B's assignment to a call, in sloppy code: the call runs, then a
    /// `ReferenceError` is thrown.
    CallExpression(Box<'a, CallExpression<'a>>),
    ArrayAssignmentTarget(Box<'a, ArrayAssignmentTarget<'a>>),
    ObjectAssignmentTarget(Box<'a, ObjectAssignmentTarget<'a>>),
}

enum_span!(AssignmentTarget {
    AssignmentTargetIdentifier,
    ComputedMemberExpression,
    StaticMemberExpression,
    PrivateFieldExpression,
    CallExpression,
    ArrayAssignmentTarget,
    ObjectAssignmentTarget,
});

impl<'a> AssignmentTarget<'a> {
    pub fn as_member_expression(&self) -> Option<MemberExpression<'_, 'a>> {
        match self {
            AssignmentTarget::ComputedMemberExpression(it) => {
                Some(MemberExpression::ComputedMemberExpression(it))
            }
            AssignmentTarget::StaticMemberExpression(it) => {
                Some(MemberExpression::StaticMemberExpression(it))
            }
            AssignmentTarget::PrivateFieldExpression(it) => {
                Some(MemberExpression::PrivateFieldExpression(it))
            }
            _ => None,
        }
    }

    /// Whether this is a simple target: no pattern.
    pub fn is_simple(&self) -> bool {
        !matches!(
            self,
            AssignmentTarget::ArrayAssignmentTarget(_)
                | AssignmentTarget::ObjectAssignmentTarget(_)
        )
    }
}

/// What `++`, `--` and a compound assignment assign to.
#[derive(Debug)]
pub enum SimpleAssignmentTarget<'a> {
    AssignmentTargetIdentifier(Box<'a, IdentifierReference<'a>>),
    ComputedMemberExpression(Box<'a, ComputedMemberExpression<'a>>),
    StaticMemberExpression(Box<'a, StaticMemberExpression<'a>>),
    PrivateFieldExpression(Box<'a, PrivateFieldExpression<'a>>),
    /// Annex B's assignment to a call, in sloppy code.
    CallExpression(Box<'a, CallExpression<'a>>),
}

enum_span!(SimpleAssignmentTarget {
    AssignmentTargetIdentifier,
    ComputedMemberExpression,
    StaticMemberExpression,
    PrivateFieldExpression,
    CallExpression,
});

impl<'a> SimpleAssignmentTarget<'a> {
    pub fn as_member_expression(&self) -> Option<MemberExpression<'_, 'a>> {
        match self {
            SimpleAssignmentTarget::ComputedMemberExpression(it) => {
                Some(MemberExpression::ComputedMemberExpression(it))
            }
            SimpleAssignmentTarget::StaticMemberExpression(it) => {
                Some(MemberExpression::StaticMemberExpression(it))
            }
            SimpleAssignmentTarget::PrivateFieldExpression(it) => {
                Some(MemberExpression::PrivateFieldExpression(it))
            }
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct ArrayAssignmentTarget<'a> {
    pub span: Span,
    pub elements: Vec<'a, Option<AssignmentTargetMaybeDefault<'a>>>,
    pub rest: Option<Box<'a, AssignmentTargetRest<'a>>>,
}

#[derive(Debug)]
pub struct ObjectAssignmentTarget<'a> {
    pub span: Span,
    pub properties: Vec<'a, AssignmentTargetProperty<'a>>,
    pub rest: Option<Box<'a, AssignmentTargetRest<'a>>>,
}

#[derive(Debug)]
pub struct AssignmentTargetRest<'a> {
    pub span: Span,
    pub target: AssignmentTarget<'a>,
}

#[derive(Debug)]
pub enum AssignmentTargetMaybeDefault<'a> {
    AssignmentTargetWithDefault(Box<'a, AssignmentTargetWithDefault<'a>>),
    AssignmentTarget(AssignmentTarget<'a>),
}

impl<'a> AssignmentTargetMaybeDefault<'a> {
    pub fn as_assignment_target(&self) -> Option<&AssignmentTarget<'a>> {
        match self {
            AssignmentTargetMaybeDefault::AssignmentTarget(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_assignment_target(&self) -> &AssignmentTarget<'a> {
        self.as_assignment_target()
            .expect("a target without a default")
    }
}

enum_span!(AssignmentTargetMaybeDefault {
    AssignmentTargetWithDefault,
    AssignmentTarget
});

#[derive(Debug)]
pub struct AssignmentTargetWithDefault<'a> {
    pub span: Span,
    pub binding: AssignmentTarget<'a>,
    pub init: Expression<'a>,
}

#[derive(Debug)]
pub enum AssignmentTargetProperty<'a> {
    AssignmentTargetPropertyIdentifier(Box<'a, AssignmentTargetPropertyIdentifier<'a>>),
    AssignmentTargetPropertyProperty(Box<'a, AssignmentTargetPropertyProperty<'a>>),
}

enum_span!(AssignmentTargetProperty {
    AssignmentTargetPropertyIdentifier,
    AssignmentTargetPropertyProperty
});

#[derive(Debug)]
pub struct AssignmentTargetPropertyIdentifier<'a> {
    pub span: Span,
    pub binding: IdentifierReference<'a>,
    pub init: Option<Expression<'a>>,
}

#[derive(Debug)]
pub struct AssignmentTargetPropertyProperty<'a> {
    pub span: Span,
    pub name: PropertyKey<'a>,
    pub binding: AssignmentTargetMaybeDefault<'a>,
    pub computed: bool,
}

#[derive(Debug)]
pub struct SequenceExpression<'a> {
    pub span: Span,
    pub expressions: Vec<'a, Expression<'a>>,
}

#[derive(Debug)]
pub struct AwaitExpression<'a> {
    pub span: Span,
    pub argument: Expression<'a>,
}

#[derive(Debug)]
pub struct ChainExpression<'a> {
    pub span: Span,
    pub expression: ChainElement<'a>,
}

#[derive(Debug)]
pub enum ChainElement<'a> {
    CallExpression(Box<'a, CallExpression<'a>>),
    ComputedMemberExpression(Box<'a, ComputedMemberExpression<'a>>),
    StaticMemberExpression(Box<'a, StaticMemberExpression<'a>>),
    PrivateFieldExpression(Box<'a, PrivateFieldExpression<'a>>),
}

enum_span!(ChainElement {
    CallExpression,
    ComputedMemberExpression,
    StaticMemberExpression,
    PrivateFieldExpression
});

impl<'a> ChainElement<'a> {
    pub fn as_member_expression(&self) -> Option<MemberExpression<'_, 'a>> {
        match self {
            ChainElement::ComputedMemberExpression(it) => {
                Some(MemberExpression::ComputedMemberExpression(it))
            }
            ChainElement::StaticMemberExpression(it) => {
                Some(MemberExpression::StaticMemberExpression(it))
            }
            ChainElement::PrivateFieldExpression(it) => {
                Some(MemberExpression::PrivateFieldExpression(it))
            }
            ChainElement::CallExpression(_) => None,
        }
    }
}

#[derive(Debug)]
pub struct ParenthesizedExpression<'a> {
    pub span: Span,
    pub expression: Expression<'a>,
}

#[derive(Debug)]
pub struct YieldExpression<'a> {
    pub span: Span,
    pub delegate: bool,
    pub argument: Option<Expression<'a>>,
}

#[derive(Debug)]
pub struct ImportExpression<'a> {
    pub span: Span,
    pub source: Expression<'a>,
    pub options: Option<Expression<'a>>,
}

// Statements.

#[derive(Debug)]
pub enum Statement<'a> {
    BlockStatement(Box<'a, BlockStatement<'a>>),
    BreakStatement(Box<'a, BreakStatement<'a>>),
    ContinueStatement(Box<'a, ContinueStatement<'a>>),
    DebuggerStatement(Box<'a, DebuggerStatement>),
    DoWhileStatement(Box<'a, DoWhileStatement<'a>>),
    EmptyStatement(Box<'a, EmptyStatement>),
    ExpressionStatement(Box<'a, ExpressionStatement<'a>>),
    ForInStatement(Box<'a, ForInStatement<'a>>),
    ForOfStatement(Box<'a, ForOfStatement<'a>>),
    ForStatement(Box<'a, ForStatement<'a>>),
    IfStatement(Box<'a, IfStatement<'a>>),
    LabeledStatement(Box<'a, LabeledStatement<'a>>),
    ReturnStatement(Box<'a, ReturnStatement<'a>>),
    SwitchStatement(Box<'a, SwitchStatement<'a>>),
    ThrowStatement(Box<'a, ThrowStatement<'a>>),
    TryStatement(Box<'a, TryStatement<'a>>),
    WhileStatement(Box<'a, WhileStatement<'a>>),
    WithStatement(Box<'a, WithStatement<'a>>),
    VariableDeclaration(Box<'a, VariableDeclaration<'a>>),
    FunctionDeclaration(Box<'a, Function<'a>>),
    ClassDeclaration(Box<'a, Class<'a>>),
    ImportDeclaration(Box<'a, ImportDeclaration<'a>>),
    ExportAllDeclaration(Box<'a, ExportAllDeclaration<'a>>),
    ExportDefaultDeclaration(Box<'a, ExportDefaultDeclaration<'a>>),
    ExportDeclaration(Box<'a, ExportDeclaration<'a>>),
    ExportNamedDeclaration(Box<'a, ExportNamedDeclaration<'a>>),
    ExportFromDeclaration(Box<'a, ExportFromDeclaration<'a>>),
}

enum_span!(Statement {
    BlockStatement,
    BreakStatement,
    ContinueStatement,
    DebuggerStatement,
    DoWhileStatement,
    EmptyStatement,
    ExpressionStatement,
    ForInStatement,
    ForOfStatement,
    ForStatement,
    IfStatement,
    LabeledStatement,
    ReturnStatement,
    SwitchStatement,
    ThrowStatement,
    TryStatement,
    WhileStatement,
    WithStatement,
    VariableDeclaration,
    FunctionDeclaration,
    ClassDeclaration,
    ImportDeclaration,
    ExportAllDeclaration,
    ExportDefaultDeclaration,
    ExportDeclaration,
    ExportNamedDeclaration,
    ExportFromDeclaration,
});

impl Statement<'_> {
    pub fn is_declaration(&self) -> bool {
        matches!(
            self,
            Statement::VariableDeclaration(_)
                | Statement::FunctionDeclaration(_)
                | Statement::ClassDeclaration(_)
        )
    }

    pub fn is_module_declaration(&self) -> bool {
        matches!(
            self,
            Statement::ImportDeclaration(_)
                | Statement::ExportAllDeclaration(_)
                | Statement::ExportDefaultDeclaration(_)
                | Statement::ExportDeclaration(_)
                | Statement::ExportNamedDeclaration(_)
                | Statement::ExportFromDeclaration(_)
        )
    }
}

#[derive(Debug)]
pub enum Declaration<'a> {
    VariableDeclaration(Box<'a, VariableDeclaration<'a>>),
    FunctionDeclaration(Box<'a, Function<'a>>),
    ClassDeclaration(Box<'a, Class<'a>>),
}

enum_span!(Declaration {
    VariableDeclaration,
    FunctionDeclaration,
    ClassDeclaration
});

#[derive(Debug)]
pub struct BlockStatement<'a> {
    pub span: Span,
    pub body: Vec<'a, Statement<'a>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub struct VariableDeclaration<'a> {
    pub span: Span,
    pub kind: VariableDeclarationKind,
    pub declarations: Vec<'a, VariableDeclarator<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VariableDeclarationKind {
    Var,
    Let,
    Const,
}

impl VariableDeclarationKind {
    pub fn is_var(self) -> bool {
        self == VariableDeclarationKind::Var
    }

    pub fn is_lexical(self) -> bool {
        !self.is_var()
    }

    pub fn is_const(self) -> bool {
        self == VariableDeclarationKind::Const
    }
}

#[derive(Debug)]
pub struct VariableDeclarator<'a> {
    pub span: Span,
    pub kind: VariableDeclarationKind,
    pub id: BindingPattern<'a>,
    pub init: Option<Expression<'a>>,
}

#[derive(Debug)]
pub struct EmptyStatement {
    pub span: Span,
}

#[derive(Debug)]
pub struct DebuggerStatement {
    pub span: Span,
}

#[derive(Debug)]
pub struct ExpressionStatement<'a> {
    pub span: Span,
    pub expression: Expression<'a>,
}

#[derive(Debug)]
pub struct IfStatement<'a> {
    pub span: Span,
    pub test: Expression<'a>,
    pub consequent: Statement<'a>,
    pub alternate: Option<Statement<'a>>,
}

#[derive(Debug)]
pub struct DoWhileStatement<'a> {
    pub span: Span,
    pub body: Statement<'a>,
    pub test: Expression<'a>,
}

#[derive(Debug)]
pub struct WhileStatement<'a> {
    pub span: Span,
    pub test: Expression<'a>,
    pub body: Statement<'a>,
}

#[derive(Debug)]
pub struct ForStatement<'a> {
    pub span: Span,
    pub init: Option<ForStatementInit<'a>>,
    pub test: Option<Expression<'a>>,
    pub update: Option<Expression<'a>>,
    pub body: Statement<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub enum ForStatementInit<'a> {
    VariableDeclaration(Box<'a, VariableDeclaration<'a>>),
    Expression(Expression<'a>),
}

impl<'a> ForStatementInit<'a> {
    pub fn as_expression(&self) -> Option<&Expression<'a>> {
        match self {
            ForStatementInit::Expression(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_expression(&self) -> &Expression<'a> {
        self.as_expression().expect("an expression")
    }
}

enum_span!(ForStatementInit {
    VariableDeclaration,
    Expression
});

#[derive(Debug)]
pub struct ForInStatement<'a> {
    pub span: Span,
    pub left: ForStatementLeft<'a>,
    pub right: Expression<'a>,
    pub body: Statement<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub struct ForOfStatement<'a> {
    pub span: Span,
    pub r#await: bool,
    pub left: ForStatementLeft<'a>,
    pub right: Expression<'a>,
    pub body: Statement<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub enum ForStatementLeft<'a> {
    VariableDeclaration(Box<'a, VariableDeclaration<'a>>),
    AssignmentTarget(AssignmentTarget<'a>),
}

impl<'a> ForStatementLeft<'a> {
    pub fn as_assignment_target(&self) -> Option<&AssignmentTarget<'a>> {
        match self {
            ForStatementLeft::AssignmentTarget(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_assignment_target(&self) -> &AssignmentTarget<'a> {
        self.as_assignment_target().expect("a target")
    }
}

enum_span!(ForStatementLeft {
    VariableDeclaration,
    AssignmentTarget
});

#[derive(Debug)]
pub struct ContinueStatement<'a> {
    pub span: Span,
    pub label: Option<LabelIdentifier<'a>>,
}

#[derive(Debug)]
pub struct BreakStatement<'a> {
    pub span: Span,
    pub label: Option<LabelIdentifier<'a>>,
}

#[derive(Debug)]
pub struct ReturnStatement<'a> {
    pub span: Span,
    pub argument: Option<Expression<'a>>,
}

#[derive(Debug)]
pub struct WithStatement<'a> {
    pub span: Span,
    pub object: Expression<'a>,
    pub body: Statement<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub struct SwitchStatement<'a> {
    pub span: Span,
    pub discriminant: Expression<'a>,
    pub cases: Vec<'a, SwitchCase<'a>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub struct SwitchCase<'a> {
    pub span: Span,
    pub test: Option<Expression<'a>>,
    pub consequent: Vec<'a, Statement<'a>>,
}

#[derive(Debug)]
pub struct LabeledStatement<'a> {
    pub span: Span,
    pub label: LabelIdentifier<'a>,
    pub body: Statement<'a>,
}

#[derive(Debug)]
pub struct ThrowStatement<'a> {
    pub span: Span,
    pub argument: Expression<'a>,
}

#[derive(Debug)]
pub struct TryStatement<'a> {
    pub span: Span,
    pub block: Box<'a, BlockStatement<'a>>,
    pub handler: Option<Box<'a, CatchClause<'a>>>,
    pub finalizer: Option<Box<'a, BlockStatement<'a>>>,
}

#[derive(Debug)]
pub struct CatchClause<'a> {
    pub span: Span,
    pub param: Option<CatchParameter<'a>>,
    pub body: Box<'a, BlockStatement<'a>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub struct CatchParameter<'a> {
    pub span: Span,
    pub pattern: BindingPattern<'a>,
}

// Patterns.

#[derive(Debug)]
pub enum BindingPattern<'a> {
    BindingIdentifier(Box<'a, BindingIdentifier<'a>>),
    ObjectPattern(Box<'a, ObjectPattern<'a>>),
    ArrayPattern(Box<'a, ArrayPattern<'a>>),
    AssignmentPattern(Box<'a, AssignmentPattern<'a>>),
}

impl<'a> BindingPattern<'a> {
    /// The name the pattern is, when it is one.
    pub fn get_identifier_name(&self) -> Option<&'a str> {
        match self {
            BindingPattern::BindingIdentifier(identifier) => Some(identifier.name),
            _ => None,
        }
    }

    /// Every name the pattern binds, in source order.
    pub fn get_binding_identifiers(&self) -> std::vec::Vec<&BindingIdentifier<'a>> {
        let mut found = std::vec::Vec::new();
        let mut open = vec![self];
        while let Some(pattern) = open.pop() {
            match pattern {
                BindingPattern::BindingIdentifier(identifier) => found.push(&**identifier),
                BindingPattern::AssignmentPattern(with) => open.push(&with.left),
                BindingPattern::ObjectPattern(object) => {
                    open.extend(object.rest.iter().map(|rest| &rest.argument));
                    open.extend(
                        object
                            .properties
                            .iter()
                            .rev()
                            .map(|property| &property.value),
                    );
                }
                BindingPattern::ArrayPattern(array) => {
                    open.extend(array.rest.iter().map(|rest| &rest.argument));
                    open.extend(array.elements.iter().rev().flatten());
                }
            }
        }
        found
    }
}

enum_span!(BindingPattern {
    BindingIdentifier,
    ObjectPattern,
    ArrayPattern,
    AssignmentPattern
});

impl<'a> BindingPattern<'a> {
    /// The identifiers the pattern binds, in source order.
    pub fn bound_names(&self, f: &mut impl FnMut(&BindingIdentifier<'a>)) {
        match self {
            BindingPattern::BindingIdentifier(it) => f(it),
            BindingPattern::ObjectPattern(it) => {
                for property in &it.properties {
                    property.value.bound_names(f);
                }
                if let Some(rest) = &it.rest {
                    rest.argument.bound_names(f);
                }
            }
            BindingPattern::ArrayPattern(it) => {
                for element in it.elements.iter().flatten() {
                    element.bound_names(f);
                }
                if let Some(rest) = &it.rest {
                    rest.argument.bound_names(f);
                }
            }
            BindingPattern::AssignmentPattern(it) => it.left.bound_names(f),
        }
    }
}

#[derive(Debug)]
pub struct AssignmentPattern<'a> {
    pub span: Span,
    pub left: BindingPattern<'a>,
    pub right: Expression<'a>,
}

#[derive(Debug)]
pub struct ObjectPattern<'a> {
    pub span: Span,
    pub properties: Vec<'a, BindingProperty<'a>>,
    pub rest: Option<Box<'a, BindingRestElement<'a>>>,
}

#[derive(Debug)]
pub struct BindingProperty<'a> {
    pub span: Span,
    pub key: PropertyKey<'a>,
    pub value: BindingPattern<'a>,
    pub shorthand: bool,
    pub computed: bool,
}

#[derive(Debug)]
pub struct ArrayPattern<'a> {
    pub span: Span,
    pub elements: Vec<'a, Option<BindingPattern<'a>>>,
    pub rest: Option<Box<'a, BindingRestElement<'a>>>,
}

#[derive(Debug)]
pub struct BindingRestElement<'a> {
    pub span: Span,
    pub argument: BindingPattern<'a>,
}

// Functions and classes.

#[derive(Debug)]
pub struct Function<'a> {
    pub span: Span,
    pub r#type: FunctionType,
    pub id: Option<BindingIdentifier<'a>>,
    pub generator: bool,
    pub r#async: bool,
    pub params: Box<'a, FormalParameters<'a>>,
    pub body: Option<Box<'a, FunctionBody<'a>>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

impl Function<'_> {
    pub fn scope_id(&self) -> ScopeId {
        self.scope_id
            .get()
            .expect("the parser gives every function a scope")
    }

    pub fn is_strict(&self) -> bool {
        self.body
            .as_ref()
            .is_some_and(|body| body.has_use_strict_directive())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FunctionType {
    FunctionDeclaration,
    FunctionExpression,
}

impl Function<'_> {
    pub fn is_expression(&self) -> bool {
        self.r#type == FunctionType::FunctionExpression
    }
}

#[derive(Debug)]
pub struct FormalParameters<'a> {
    pub span: Span,
    pub kind: FormalParameterKind,
    pub items: Vec<'a, FormalParameter<'a>>,
    pub rest: Option<Box<'a, FormalParameterRest<'a>>>,
}

impl FormalParameters<'_> {
    /// Whether the list is plain: identifiers without defaults or a rest.
    pub fn is_simple_parameter_list(&self) -> bool {
        self.rest.is_none()
            && self.items.iter().all(|item| {
                item.initializer.is_none()
                    && matches!(item.pattern, BindingPattern::BindingIdentifier(_))
            })
    }
}

#[derive(Debug)]
pub struct FormalParameter<'a> {
    pub span: Span,
    pub pattern: BindingPattern<'a>,
    pub initializer: Option<Box<'a, Expression<'a>>>,
}

#[derive(Debug)]
pub struct FormalParameterRest<'a> {
    pub span: Span,
    pub rest: BindingRestElement<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormalParameterKind {
    FormalParameter,
    UniqueFormalParameters,
    ArrowFormalParameters,
}

#[derive(Debug)]
pub struct FunctionBody<'a> {
    pub span: Span,
    pub directives: Vec<'a, Directive<'a>>,
    pub statements: Vec<'a, Statement<'a>>,
}

impl FunctionBody<'_> {
    pub fn has_use_strict_directive(&self) -> bool {
        self.directives
            .iter()
            .any(|directive| directive.directive == b"use strict")
    }
}

#[derive(Debug)]
pub struct ArrowFunctionExpression<'a> {
    pub span: Span,
    pub r#async: bool,
    pub params: Box<'a, FormalParameters<'a>>,
    pub body: ArrowFunctionBody<'a>,
    pub scope_id: Cell<Option<ScopeId>>,
}

impl ArrowFunctionExpression<'_> {
    pub fn scope_id(&self) -> ScopeId {
        self.scope_id
            .get()
            .expect("the parser gives every arrow a scope")
    }
}

#[derive(Debug)]
pub enum ArrowFunctionBody<'a> {
    FunctionBody(Box<'a, FunctionBody<'a>>),
    Expression(Expression<'a>),
}

impl<'a> ArrowFunctionBody<'a> {
    pub fn as_expression(&self) -> Option<&Expression<'a>> {
        match self {
            ArrowFunctionBody::Expression(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_expression(&self) -> &Expression<'a> {
        self.as_expression().expect("an expression")
    }
}

enum_span!(ArrowFunctionBody {
    FunctionBody,
    Expression
});

#[derive(Debug)]
pub struct Class<'a> {
    pub span: Span,
    pub r#type: ClassType,
    pub id: Option<BindingIdentifier<'a>>,
    pub heritage: Option<ClassHeritage<'a>>,
    pub body: Box<'a, ClassBody<'a>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

impl Class<'_> {
    pub fn scope_id(&self) -> ScopeId {
        self.scope_id
            .get()
            .expect("the parser gives every class a scope")
    }
}

#[derive(Debug)]
pub struct ClassHeritage<'a> {
    pub expression: Expression<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClassType {
    ClassDeclaration,
    ClassExpression,
}

impl Class<'_> {
    pub fn is_declaration(&self) -> bool {
        self.r#type == ClassType::ClassDeclaration
    }
}

#[derive(Debug)]
pub struct ClassBody<'a> {
    pub span: Span,
    pub body: Vec<'a, ClassElement<'a>>,
}

#[derive(Debug)]
pub enum ClassElement<'a> {
    StaticBlock(Box<'a, StaticBlock<'a>>),
    MethodDefinition(Box<'a, MethodDefinition<'a>>),
    PropertyDefinition(Box<'a, PropertyDefinition<'a>>),
}

enum_span!(ClassElement {
    StaticBlock,
    MethodDefinition,
    PropertyDefinition
});

#[derive(Debug)]
pub struct MethodDefinition<'a> {
    pub span: Span,
    pub key: PropertyKey<'a>,
    pub value: Box<'a, Function<'a>>,
    pub kind: MethodDefinitionKind,
    pub computed: bool,
    pub r#static: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MethodDefinitionKind {
    Constructor,
    Method,
    Get,
    Set,
}

impl MethodDefinitionKind {
    pub fn is_accessor(self) -> bool {
        matches!(self, MethodDefinitionKind::Get | MethodDefinitionKind::Set)
    }
}

#[derive(Debug)]
pub struct PropertyDefinition<'a> {
    pub span: Span,
    pub key: PropertyKey<'a>,
    pub value: Option<Expression<'a>>,
    pub computed: bool,
    pub r#static: bool,
    /// The scope the initialiser is evaluated in, as a method's body would be.
    pub scope_id: Cell<Option<ScopeId>>,
}

#[derive(Debug)]
pub struct StaticBlock<'a> {
    pub span: Span,
    pub body: Vec<'a, Statement<'a>>,
    pub scope_id: Cell<Option<ScopeId>>,
}

// Modules.

#[derive(Debug)]
pub struct ImportDeclaration<'a> {
    pub span: Span,
    /// `None` for `import 'x'`.
    pub specifiers: Option<Vec<'a, ImportDeclarationSpecifier<'a>>>,
    pub source: StringLiteral<'a>,
    pub with_clause: Option<Box<'a, WithClause<'a>>>,
}

#[derive(Debug)]
pub enum ImportDeclarationSpecifier<'a> {
    ImportSpecifier(Box<'a, ImportSpecifier<'a>>),
    ImportDefaultSpecifier(Box<'a, ImportDefaultSpecifier<'a>>),
    ImportNamespaceSpecifier(Box<'a, ImportNamespaceSpecifier<'a>>),
}

enum_span!(ImportDeclarationSpecifier {
    ImportSpecifier,
    ImportDefaultSpecifier,
    ImportNamespaceSpecifier
});

impl<'a> ImportDeclarationSpecifier<'a> {
    pub fn local(&self) -> &BindingIdentifier<'a> {
        match self {
            ImportDeclarationSpecifier::ImportSpecifier(it) => &it.local,
            ImportDeclarationSpecifier::ImportDefaultSpecifier(it) => &it.local,
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(it) => &it.local,
        }
    }
}

#[derive(Debug)]
pub struct ImportSpecifier<'a> {
    pub span: Span,
    pub imported: ModuleExportName<'a>,
    pub local: BindingIdentifier<'a>,
}

#[derive(Debug)]
pub struct ImportDefaultSpecifier<'a> {
    pub span: Span,
    pub local: BindingIdentifier<'a>,
}

#[derive(Debug)]
pub struct ImportNamespaceSpecifier<'a> {
    pub span: Span,
    pub local: BindingIdentifier<'a>,
}

#[derive(Debug)]
pub struct WithClause<'a> {
    pub span: Span,
    pub with_entries: Vec<'a, ImportAttribute<'a>>,
}

#[derive(Debug)]
pub struct ImportAttribute<'a> {
    pub span: Span,
    pub key: ImportAttributeKey<'a>,
    pub value: StringLiteral<'a>,
}

#[derive(Debug)]
pub enum ImportAttributeKey<'a> {
    Identifier(IdentifierName<'a>),
    StringLiteral(StringLiteral<'a>),
}

impl GetSpan for ImportAttributeKey<'_> {
    fn span(&self) -> Span {
        match self {
            ImportAttributeKey::Identifier(it) => it.span,
            ImportAttributeKey::StringLiteral(it) => it.span,
        }
    }
}

/// `export var x`, `export function f() {}`, `export class C {}`.
#[derive(Debug)]
pub struct ExportDeclaration<'a> {
    pub span: Span,
    pub declaration: Declaration<'a>,
}

/// `export { a, b as c }`.
#[derive(Debug)]
pub struct ExportNamedDeclaration<'a> {
    pub span: Span,
    pub specifiers: Vec<'a, ExportSpecifier<'a>>,
}

/// `export { a, b as c } from 'm'`.
#[derive(Debug)]
pub struct ExportFromDeclaration<'a> {
    pub span: Span,
    pub specifiers: Vec<'a, ExportSpecifier<'a>>,
    pub source: StringLiteral<'a>,
    pub with_clause: Option<Box<'a, WithClause<'a>>>,
}

#[derive(Debug)]
pub struct ExportDefaultDeclaration<'a> {
    pub span: Span,
    pub declaration: ExportDefaultDeclarationKind<'a>,
}

/// `export * from 'm'`, `export * as ns from 'm'`.
#[derive(Debug)]
pub struct ExportAllDeclaration<'a> {
    pub span: Span,
    pub exported: Option<ModuleExportName<'a>>,
    pub source: StringLiteral<'a>,
    pub with_clause: Option<Box<'a, WithClause<'a>>>,
}

#[derive(Debug)]
pub struct ExportSpecifier<'a> {
    pub span: Span,
    pub local: ModuleExportName<'a>,
    pub exported: ModuleExportName<'a>,
}

#[derive(Debug)]
pub enum ExportDefaultDeclarationKind<'a> {
    FunctionDeclaration(Box<'a, Function<'a>>),
    ClassDeclaration(Box<'a, Class<'a>>),
    Expression(Expression<'a>),
}

impl<'a> ExportDefaultDeclarationKind<'a> {
    pub fn as_expression(&self) -> Option<&Expression<'a>> {
        match self {
            ExportDefaultDeclarationKind::Expression(it) => Some(it),
            _ => None,
        }
    }

    pub fn to_expression(&self) -> &Expression<'a> {
        self.as_expression().expect("an expression")
    }
}

enum_span!(ExportDefaultDeclarationKind {
    FunctionDeclaration,
    ClassDeclaration,
    Expression
});

#[derive(Debug)]
pub enum ModuleExportName<'a> {
    IdentifierName(IdentifierName<'a>),
    IdentifierReference(IdentifierReference<'a>),
    StringLiteral(StringLiteral<'a>),
}

impl<'a> ModuleExportName<'a> {
    /// The name, `None` for a string with a lone surrogate (which is no valid name).
    pub fn name(&self) -> std::borrow::Cow<'a, str> {
        match self {
            ModuleExportName::IdentifierName(it) => it.name.into(),
            ModuleExportName::IdentifierReference(it) => it.name.into(),
            ModuleExportName::StringLiteral(it) => match it.value() {
                Cooked::Utf8(text) => text,
                Cooked::Units(units) => String::from_utf16_lossy(&units).into(),
            },
        }
    }
}

impl GetSpan for ModuleExportName<'_> {
    fn span(&self) -> Span {
        match self {
            ModuleExportName::IdentifierName(it) => it.span,
            ModuleExportName::IdentifierReference(it) => it.span,
            ModuleExportName::StringLiteral(it) => it.span,
        }
    }
}

spanned!(
    Hashbang,
    Directive,
    NumericLiteral,
    BigIntLiteral,
    StringLiteral,
    RegExpLiteral,
    TemplateLiteral,
    TemplateElement,
    IdentifierName,
    IdentifierReference,
    BindingIdentifier,
    LabelIdentifier,
    PrivateIdentifier,
    ArrayExpression,
    ObjectExpression,
    ObjectProperty,
    TaggedTemplateExpression,
    ComputedMemberExpression,
    StaticMemberExpression,
    PrivateFieldExpression,
    CallExpression,
    NewExpression,
    SpreadElement,
    UpdateExpression,
    UnaryExpression,
    BinaryExpression,
    PrivateInExpression,
    LogicalExpression,
    ConditionalExpression,
    AssignmentExpression,
    ArrayAssignmentTarget,
    ObjectAssignmentTarget,
    AssignmentTargetRest,
    AssignmentTargetWithDefault,
    AssignmentTargetPropertyIdentifier,
    AssignmentTargetPropertyProperty,
    SequenceExpression,
    AwaitExpression,
    ChainExpression,
    ParenthesizedExpression,
    YieldExpression,
    ImportExpression,
    Program,
    BlockStatement,
    VariableDeclaration,
    VariableDeclarator,
    ExpressionStatement,
    IfStatement,
    DoWhileStatement,
    WhileStatement,
    ForStatement,
    ForInStatement,
    ForOfStatement,
    ContinueStatement,
    BreakStatement,
    ReturnStatement,
    WithStatement,
    SwitchStatement,
    SwitchCase,
    LabeledStatement,
    ThrowStatement,
    TryStatement,
    CatchClause,
    CatchParameter,
    AssignmentPattern,
    ObjectPattern,
    BindingProperty,
    ArrayPattern,
    BindingRestElement,
    Function,
    FormalParameters,
    FormalParameter,
    FormalParameterRest,
    FunctionBody,
    ArrowFunctionExpression,
    Class,
    ClassBody,
    MethodDefinition,
    PropertyDefinition,
    StaticBlock,
    ImportDeclaration,
    ImportSpecifier,
    ImportDefaultSpecifier,
    ImportNamespaceSpecifier,
    WithClause,
    ImportAttribute,
    ExportDeclaration,
    ExportNamedDeclaration,
    ExportFromDeclaration,
    ExportDefaultDeclaration,
    ExportAllDeclaration,
    ExportSpecifier,
);
