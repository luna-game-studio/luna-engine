//! Expressions.

use crate::syntax::ast::GetSpan;
use crate::syntax::ast::*;
use crate::syntax::ast::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

use super::{Compiled, Compiler, Var, utf16};
use crate::bytecode::{Builder, CodeKind, Op, Reg};
use crate::front::SyntaxError;
use crate::limits::LIMB_OPS_PER_UNIT;
use crate::runtime::Runtime;
use luna_js_num::Form;

fn binary_op(operator: BinaryOperator) -> Op {
    match operator {
        BinaryOperator::Equality => Op::Eq,
        BinaryOperator::Inequality => Op::Ne,
        BinaryOperator::StrictEquality => Op::StrictEq,
        BinaryOperator::StrictInequality => Op::StrictNe,
        BinaryOperator::LessThan => Op::Lt,
        BinaryOperator::LessEqualThan => Op::Le,
        BinaryOperator::GreaterThan => Op::Gt,
        BinaryOperator::GreaterEqualThan => Op::Ge,
        BinaryOperator::Addition => Op::Add,
        BinaryOperator::Subtraction => Op::Sub,
        BinaryOperator::Multiplication => Op::Mul,
        BinaryOperator::Division => Op::Div,
        BinaryOperator::Remainder => Op::Mod,
        BinaryOperator::Exponential => Op::Exp,
        BinaryOperator::ShiftLeft => Op::Shl,
        BinaryOperator::ShiftRight => Op::Shr,
        BinaryOperator::ShiftRightZeroFill => Op::UShr,
        BinaryOperator::BitwiseOR => Op::BitOr,
        BinaryOperator::BitwiseXOR => Op::BitXor,
        BinaryOperator::BitwiseAnd => Op::BitAnd,
        BinaryOperator::In => Op::In,
        BinaryOperator::Instanceof => Op::InstanceOf,
    }
}

/// Whether evaluating `e` reads no binding after writing its result: its value can be
/// compiled straight into a variable's register.
fn writes_result_last(e: &Expression) -> bool {
    matches!(
        e.without_parentheses(),
        Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::Identifier(_)
            | Expression::ThisExpression(_)
            | Expression::BinaryExpression(_)
            | Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::CallExpression(_)
            | Expression::NewExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::ArrowFunctionExpression(_)
    )
}

/// Whether evaluating `e` runs no code and assigns nothing.
fn is_simple(e: &Expression) -> bool {
    matches!(
        e.without_parentheses(),
        Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::Identifier(_)
            | Expression::ThisExpression(_)
    )
}

/// A member expression taken apart: the object, and the property as a name or an
/// expression.
pub(super) enum Key<'a, 'b> {
    Name(&'b str),
    Computed(&'b Expression<'a>),
    /// A private name, spelled without its `#`.
    Private(&'b str),
}

fn member<'a, 'b>(member: MemberExpression<'b, 'a>) -> (&'b Expression<'a>, Key<'a, 'b>, bool) {
    match member {
        MemberExpression::StaticMemberExpression(m) => {
            (&m.object, Key::Name(m.property.name), m.optional)
        }
        MemberExpression::ComputedMemberExpression(m) => {
            (&m.object, Key::Computed(&m.expression), m.optional)
        }
        MemberExpression::PrivateFieldExpression(m) => {
            (&m.object, Key::Private(m.field.name), m.optional)
        }
    }
}

/// Where a call's arguments are.
enum Arguments {
    /// In registers that follow each other, from this one.
    Registers(Reg),
    /// In an array: there is a spread argument.
    Array(Reg),
}

/// A member being read or written: the object's register, and the key's as a constant or
/// a register.
#[derive(Clone, Copy)]
pub(super) enum Place {
    Field(Reg, u32),
    Elem(Reg, Reg),
    /// The object's register and the private name's.
    Private(Reg, Reg),
    /// A property of `super`: where the lookup starts, the key, and `this`.
    Super(Reg, Reg, Reg),
}

impl Place {
    /// The register of what a call of the member gets as `this`.
    fn this(self) -> Reg {
        match self {
            Place::Field(object, _) | Place::Elem(object, _) | Place::Private(object, _) => object,
            Place::Super(_, _, this) => this,
        }
    }
}

impl<'a> Compiler<'a, '_> {
    /// Compiles `e` so that its value ends in `dst`.
    pub(super) fn expr(&mut self, e: &Expression<'a>, dst: Reg) -> Compiled {
        let e = e.without_parentheses();
        let mark = self.f().b.top;
        let compiled = self.expr_inner(e, dst);
        self.f().b.top = mark;
        compiled
    }

    /// Compiles `e` into a new temporary.
    pub(super) fn value(&mut self, e: &Expression<'a>) -> Compiled<Reg> {
        let dst = self.temp();
        self.expr(e, dst)?;
        Ok(dst)
    }

    /// Evaluates `e` for what it does, its value unused: an update of a binding that lives
    /// in a register is one instruction in place, since `x++` and `++x` differ only in
    /// their value.
    pub(super) fn effect(&mut self, e: &Expression<'a>) -> Compiled {
        if let Expression::UpdateExpression(update) = e.without_parentheses()
            && let SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) = &update.argument
            && let resolved = self.reference(identifier)
            && let Var::Reg(register) = resolved.var
            && !resolved.check
            && !resolved.constant
            && !resolved.quiet
            && resolved.found.is_none()
        {
            let op = match update.operator {
                UpdateOperator::Increment => Op::Inc,
                UpdateOperator::Decrement => Op::Dec,
            };
            self.emit(op, &[register, register]);
            return Ok(());
        }
        self.value(e).map(|_| ())
    }

    /// A register holding the value of `e`: the binding's own when `e` names one that
    /// lives in a register and `stable` says nothing evaluated before the value is used
    /// can assign to it.
    pub(super) fn operand(&mut self, e: &Expression<'a>, stable: bool) -> Compiled<Reg> {
        if stable
            && let Expression::Identifier(identifier) = e.without_parentheses()
            && let resolved = self.reference(identifier)
            && let Var::Reg(register) = resolved.var
            && !resolved.check
            && resolved.found.is_none()
        {
            return Ok(register);
        }
        self.value(e)
    }

    /// Compiles `e` into a binding's register `dst`, through a temporary when `e` could
    /// read the binding after its result is written.
    pub(super) fn expr_into_binding(
        &mut self,
        e: &Expression<'a>,
        name: &str,
        dst: Reg,
    ) -> Compiled {
        if writes_result_last(e) {
            return self.named(e, &utf16(name), dst);
        }
        let value = self.value(e)?;
        self.emit(Op::Move, &[dst, value]);
        Ok(())
    }

    fn expr_inner(&mut self, e: &Expression<'a>, dst: Reg) -> Compiled {
        match e {
            Expression::BooleanLiteral(literal) => {
                self.emit(
                    if literal.value {
                        Op::LoadTrue
                    } else {
                        Op::LoadFalse
                    },
                    &[dst],
                );
            }
            Expression::NullLiteral(_) => self.emit(Op::LoadNull, &[dst]),
            Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::RegExpLiteral(_) => self.literal(e, dst)?,
            Expression::TemplateLiteral(template) => self.template(template, dst)?,
            Expression::Identifier(identifier) => self.identifier(identifier, dst),
            Expression::ThisExpression(_) => self.load_this(dst),
            Expression::ArrayExpression(array) => {
                let literal = self.temp();
                self.array_literal(&array.elements, literal)?;
                self.emit(Op::Move, &[dst, literal]);
            }
            Expression::ObjectExpression(object) => self.object(object, dst)?,
            Expression::UnaryExpression(unary) => self.unary(unary, dst)?,
            Expression::UpdateExpression(update) => self.update(update, dst)?,
            Expression::BinaryExpression(binary) => self.binary(binary, dst)?,
            Expression::LogicalExpression(logical) => {
                self.expr(&logical.left, dst)?;
                let end = self.label();
                self.short_circuit(logical.operator, dst, end);
                self.expr(&logical.right, dst)?;
                self.bind(end);
            }
            Expression::ConditionalExpression(conditional) => {
                let (otherwise, end) = (self.label(), self.label());
                let test = self.operand(&conditional.test, true)?;
                self.jump(Op::JumpIfFalse, Some(test), otherwise);
                self.expr(&conditional.consequent, dst)?;
                self.jump(Op::Jump, None, end);
                self.bind(otherwise);
                self.expr(&conditional.alternate, dst)?;
                self.bind(end);
            }
            Expression::AssignmentExpression(assignment) => self.assign(assignment, dst)?,
            Expression::SequenceExpression(sequence) => {
                for expression in &sequence.expressions {
                    self.expr(expression, dst)?;
                }
            }
            Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_) => {
                let member_expression = e.as_member_expression().expect("a member expression");
                self.member_get(member_expression, e.span(), dst)?;
            }
            Expression::ChainExpression(chain) => self.chain(chain, dst)?,
            Expression::CallExpression(call) => self.call(call, dst)?,
            Expression::NewExpression(new) => self.new_expression(new, dst)?,
            Expression::NewTarget(_) => self.emit(Op::LoadNewTarget, &[dst]),
            Expression::ImportMeta(_) => {
                let module = self.module_register();
                self.emit(Op::ImportMeta, &[dst, module]);
            }
            Expression::ImportExpression(import) => self.import_call(import, dst)?,
            Expression::FunctionExpression(function) => {
                self.function_object(function, CodeKind::Function, &[], function.span, dst)?;
            }
            Expression::TaggedTemplateExpression(tagged) => self.tagged_template(tagged, dst)?,
            Expression::ArrowFunctionExpression(arrow) => self.arrow(arrow, &[], dst)?,
            Expression::ClassExpression(class) => {
                self.class(class, super::class::ClassName::Units(&[]), dst)?;
            }
            Expression::PrivateInExpression(private) => self.private_in(private, dst)?,
            Expression::YieldExpression(expression) => self.yield_expression(expression, dst)?,
            Expression::AwaitExpression(expression) => self.await_expression(expression, dst)?,
            other => return self.unsupported("this syntax", other.span()),
        }
        Ok(())
    }

    #[inline(never)]
    fn callee_binding(&mut self, identifier: &IdentifierReference<'a>, callee: Reg, this: Reg) {
        let resolved = self.reference(identifier);
        self.position(identifier.span);
        self.read(resolved, callee);
        match resolved.found {
            Some(found) => self.emit(Op::ScopeThis, &[this, found]),
            None => self.emit(Op::LoadUndefined, &[this]),
        }
    }

    #[inline(never)]
    fn callee_member(
        &mut self,
        e: MemberExpression<'_, 'a>,
        span: Span,
        callee: Reg,
        this: Reg,
    ) -> Compiled {
        let (object, key, optional) = member(e);
        let place = self.place(object, key, optional, false)?;
        self.emit(Op::Move, &[this, place.this()]);
        self.position(span);
        self.get(place, callee);
        Ok(())
    }

    #[inline(never)]
    fn callee_chain(
        &mut self,
        e: MemberExpression<'_, 'a>,
        span: Span,
        callee: Reg,
        this: Reg,
    ) -> Compiled {
        let (object, key, optional) = member(e);
        let (short, end) = (self.label(), self.label());
        self.emit(Op::LoadUndefined, &[this]);
        self.f().chains.push(short);
        let place = self.place(object, key, optional, false);
        self.f().chains.pop();
        let place = place?;
        self.emit(Op::Move, &[this, place.this()]);
        self.position(span);
        self.get(place, callee);
        self.jump(Op::Jump, None, end);
        self.bind(short);
        self.emit(Op::LoadUndefined, &[callee]);
        self.bind(end);
        Ok(())
    }

    // What `expr_inner` hands on: each out of line, so that the recursion through it keeps
    // a small frame.

    #[inline(never)]
    fn literal(&mut self, e: &Expression<'a>, dst: Reg) -> Compiled {
        match e {
            Expression::NumericLiteral(literal) => self.load_number(number_of(literal), dst),
            Expression::BigIntLiteral(literal) => {
                let limbs = bigint_of(self.rt, literal)?;
                let value = self.rt.heap.alloc(crate::bigint::BigInt::from_limbs(limbs));
                let constant = self
                    .f()
                    .b
                    .constant(crate::bytecode::Constant::Value(value.into()));
                self.emit(Op::LoadConst, &[dst, constant]);
            }
            Expression::StringLiteral(literal) => {
                let units: Vec<u16> = literal.value().units();
                self.load_string(&units, dst);
            }
            Expression::RegExpLiteral(literal) => {
                let pattern = regexp_of(self.rt, &self.source, literal)?;
                let constant = self
                    .f()
                    .b
                    .constant(crate::bytecode::Constant::Value(pattern.into()));
                self.emit(Op::NewRegExp, &[dst, constant]);
            }
            _ => unreachable!("a literal"),
        }
        Ok(())
    }

    #[inline(never)]
    fn identifier(&mut self, identifier: &IdentifierReference<'a>, dst: Reg) {
        let resolved = self.reference(identifier);
        self.position(identifier.span);
        self.read(resolved, dst);
    }

    #[inline(never)]
    fn member_get(&mut self, e: MemberExpression<'_, 'a>, span: Span, dst: Reg) -> Compiled {
        let (object, key, optional) = member(e);
        let place = self.place(object, key, optional, true)?;
        self.position(span);
        self.get(place, dst);
        Ok(())
    }

    #[inline(never)]
    fn chain(&mut self, chain: &ChainExpression<'a>, dst: Reg) -> Compiled {
        let (short, end) = (self.label(), self.label());
        self.f().chains.push(short);
        let compiled = match &chain.expression {
            ChainElement::CallExpression(call) => self.call(call, dst),
            element => {
                let member_expression =
                    element.as_member_expression().expect("a member expression");
                self.member_get(member_expression, chain.span, dst)
            }
        };
        self.f().chains.pop();
        compiled?;
        self.jump(Op::Jump, None, end);
        self.bind(short);
        self.emit(Op::LoadUndefined, &[dst]);
        self.bind(end);
        Ok(())
    }

    #[inline(never)]
    fn new_expression(&mut self, new: &NewExpression<'a>, dst: Reg) -> Compiled {
        let callee = self.value(&new.callee)?;
        match self.arguments(&new.arguments, false)? {
            Arguments::Registers(first) => {
                self.position(new.span);
                let count = new.arguments.len() as u32;
                self.emit(Op::Construct, &[dst, callee, first, count]);
            }
            Arguments::Array(array) => {
                self.position(new.span);
                self.emit(Op::ConstructArray, &[dst, callee, array]);
            }
        }
        self.name_callee(&new.callee);
        Ok(())
    }

    #[inline(never)]
    fn await_expression(&mut self, expression: &AwaitExpression<'a>, dst: Reg) -> Compiled {
        let value = self.value(&expression.argument)?;
        self.position(expression.span);
        self.emit_await(value, dst);
        Ok(())
    }

    #[inline(never)]
    fn import_call(&mut self, import: &ImportExpression<'a>, dst: Reg) -> Compiled {
        let specifier = self.temp();
        self.expr(&import.source, specifier)?;
        let options = self.temp();
        match &import.options {
            Some(options_expression) => self.expr(options_expression, options)?,
            None => self.emit(Op::LoadUndefined, &[options]),
        }
        self.position(import.span);
        self.emit(Op::ImportCall, &[dst, specifier, options]);
        Ok(())
    }

    /// After the left operand of a logical operator is in `value`: leaves for `end` when
    /// the operator does not evaluate its right operand.
    pub(super) fn short_circuit(
        &mut self,
        operator: LogicalOperator,
        value: Reg,
        end: super::Label,
    ) {
        match operator {
            LogicalOperator::And => self.jump(Op::JumpIfFalse, Some(value), end),
            LogicalOperator::Or => self.jump(Op::JumpIfTrue, Some(value), end),
            LogicalOperator::Coalesce => {
                let right = self.label();
                self.jump(Op::JumpIfNullish, Some(value), right);
                self.jump(Op::Jump, None, end);
                self.bind(right);
            }
        }
    }

    pub(super) fn call(&mut self, call: &CallExpression<'a>, dst: Reg) -> Compiled {
        if let Expression::Super(_) = call.callee {
            return self.super_call(call, dst);
        }
        if let Some(&site) = self.eval_calls.get(&call.span.start) {
            return self.eval_call(call, site, dst);
        }
        let (callee, this) = self.callee_parts(call)?;
        match self.arguments(&call.arguments, false)? {
            Arguments::Registers(first) => {
                self.position(call.span);
                let count = call.arguments.len() as u32;
                self.emit(Op::Call, &[dst, callee, this, first, count]);
            }
            Arguments::Array(array) => {
                self.position(call.span);
                self.emit(Op::CallArray, &[dst, callee, this, array]);
            }
        }
        self.name_callee(&call.callee);
        Ok(())
    }

    /// Records what the call just emitted calls, when `callee` names it: a name or a
    /// member with a name.
    #[inline(never)]
    pub(super) fn name_callee(&mut self, callee: &Expression<'a>) {
        let name = match callee.without_parentheses() {
            Expression::Identifier(identifier) => identifier.name,
            Expression::StaticMemberExpression(member) => member.property.name,
            _ => return,
        };
        let name = self.name_const(name);
        self.f().b.name_callee(name);
    }

    /// Evaluates what a call calls, its `this` and its arguments: their registers, the
    /// arguments' being the first of as many as there are. The call has no spread argument.
    pub(super) fn call_parts(&mut self, call: &CallExpression<'a>) -> Compiled<(Reg, Reg, Reg)> {
        let (callee, this) = self.callee_parts(call)?;
        match self.arguments(&call.arguments, false)? {
            Arguments::Registers(first) => Ok((callee, this, first)),
            Arguments::Array(_) => unreachable!("a call with a spread argument has its own path"),
        }
    }

    /// Evaluates what a call calls and its `this`.
    pub(super) fn callee_parts(&mut self, call: &CallExpression<'a>) -> Compiled<(Reg, Reg)> {
        let (callee, this) = (self.temp(), self.temp());
        let callee_expression = call.callee.without_parentheses();
        match callee_expression {
            // A name a `with` object has: the object is `this`.
            Expression::Identifier(identifier) => self.callee_binding(identifier, callee, this),
            // `(a?.b)()`: the chain ends before the call, and `a` is still `this`.
            Expression::ChainExpression(chain)
                if let Some(member_expression) = chain.expression.as_member_expression() =>
            {
                self.callee_chain(member_expression, chain.span, callee, this)?;
            }
            // A method call: the object is `this`.
            e if let Some(member_expression) = e.as_member_expression() => {
                self.callee_member(member_expression, e.span(), callee, this)?;
            }
            _ => {
                self.expr(callee_expression, callee)?;
                self.emit(Op::LoadUndefined, &[this]);
            }
        }
        self.f().b.top = this + 1;
        if call.optional {
            let short = *self
                .f()
                .chains
                .last()
                .expect("an optional call is in a chain");
            self.jump(Op::JumpIfNullish, Some(callee), short);
        }
        Ok((callee, this))
    }

    /// The arguments of a call in an array.
    pub(super) fn argument_array(&mut self, arguments: &[Argument<'a>]) -> Compiled<Reg> {
        match self.arguments(arguments, true)? {
            Arguments::Array(array) => Ok(array),
            Arguments::Registers(_) => unreachable!("asked for an array"),
        }
    }

    /// Evaluates the arguments of a call into registers that follow each other, or with a
    /// spread argument or when `array` asks into an array.
    fn arguments(&mut self, arguments: &[Argument<'a>], array: bool) -> Compiled<Arguments> {
        if array || arguments.iter().any(Argument::is_spread) {
            let array = self.temp();
            self.emit(Op::NewArray, &[array]);
            for argument in arguments {
                let value = match argument {
                    Argument::SpreadElement(spread) => {
                        let value = self.value(&spread.argument)?;
                        self.position(spread.span);
                        self.emit(Op::ArraySpread, &[array, value]);
                        self.f().b.top = array + 1;
                        continue;
                    }
                    argument => self.value(argument.to_expression())?,
                };
                self.emit(Op::ArrayPush, &[array, value]);
                self.f().b.top = array + 1;
            }
            return Ok(Arguments::Array(array));
        }
        let first = self.f().b.top;
        for argument in arguments {
            let register = self.temp();
            self.expr(argument.to_expression(), register)?;
        }
        Ok(Arguments::Registers(first))
    }

    /// The elements of an array literal, appended to the array in `literal`.
    #[inline(never)]
    fn array_literal(&mut self, elements: &[ArrayExpressionElement<'a>], literal: Reg) -> Compiled {
        self.emit(Op::NewArray, &[literal]);
        for element in elements {
            match element {
                ArrayExpressionElement::Elision(_) => self.emit(Op::ArrayHole, &[literal]),
                ArrayExpressionElement::SpreadElement(spread) => {
                    let value = self.value(&spread.argument)?;
                    self.position(spread.span);
                    self.emit(Op::ArraySpread, &[literal, value]);
                }
                _ => {
                    let value = self.value(element.to_expression())?;
                    self.emit(Op::ArrayPush, &[literal, value]);
                }
            }
            self.f().b.top = literal + 1;
        }
        Ok(())
    }

    /// `` tag`a${b}c` ``: the tag is called with the site's template object and the values
    /// of the substitutions; a member tag with its object as `this`.
    #[inline(never)]
    fn tagged_template(&mut self, tagged: &TaggedTemplateExpression<'a>, dst: Reg) -> Compiled {
        let (callee, this, first, count) = self.tagged_parts(tagged)?;
        self.emit(Op::Call, &[dst, callee, this, first, count]);
        self.name_callee(&tagged.tag);
        Ok(())
    }

    /// Evaluates what a tagged template calls, its `this` and its arguments: their
    /// registers, and how many arguments there are.
    pub(super) fn tagged_parts(
        &mut self,
        tagged: &TaggedTemplateExpression<'a>,
    ) -> Compiled<(Reg, Reg, Reg, u32)> {
        let (callee, this) = (self.temp(), self.temp());
        match tagged
            .tag
            .without_parentheses()
            .as_member_expression()
            .map(member)
        {
            Some((object, key, optional)) => {
                let place = self.place(object, key, optional, false)?;
                self.emit(Op::Move, &[this, place.this()]);
                self.position(tagged.tag.span());
                self.get(place, callee);
            }
            None => {
                self.expr(&tagged.tag, callee)?;
                self.emit(Op::LoadUndefined, &[this]);
            }
        }
        self.f().b.top = this + 1;
        let first = self.temp();
        let quasis = &tagged.quasi.quasis;
        let cooked = quasis.iter().map(|quasi| {
            quasi.cooked().map(|cooked| {
                crate::string::JsString::from_utf16(&mut self.rt.heap, &cooked.units())
            })
        });
        let cooked: Box<[_]> = cooked.collect();
        let raw = quasis.iter().map(|quasi| {
            // The raw text's line terminators are each a line feed.
            let raw = quasi.raw_value().units();
            crate::string::JsString::from_utf16(&mut self.rt.heap, &raw)
        });
        let raw: Box<[_]> = raw.collect();
        let constant = self
            .f()
            .b
            .constant(crate::bytecode::Constant::Template(cooked, raw));
        self.emit(Op::GetTemplate, &[first, constant]);
        for expression in &tagged.quasi.expressions {
            let register = self.temp();
            self.expr(expression, register)?;
        }
        self.position(tagged.span);
        let count = tagged.quasi.expressions.len() as u32 + 1;
        Ok((callee, this, first, count))
    }

    /// Evaluates the object of a member expression, and its key when it is computed. In an
    /// optional chain a nullish object leaves for the chain's end. `stable` says nothing is
    /// evaluated between this and the access.
    fn place(
        &mut self,
        object: &Expression<'a>,
        key: Key<'a, '_>,
        optional: bool,
        stable: bool,
    ) -> Compiled<Place> {
        if let Expression::Super(_) = object {
            // `this` is read before the key is evaluated, the base after.
            let this = self.temp();
            self.load_this(this);
            let key = match key {
                Key::Name(name) => {
                    let key = self.temp();
                    self.load_string(&utf16(name), key);
                    key
                }
                Key::Computed(expression) => self.value(expression)?,
                Key::Private(_) => unreachable!("the analysis refuses super.#name"),
            };
            let (base, function) = (self.temp(), self.super_function());
            self.emit(Op::SuperBase, &[base, function]);
            return Ok(Place::Super(base, key, this));
        }
        let key_is_simple = match &key {
            Key::Name(_) | Key::Private(_) => true,
            Key::Computed(expression) => is_simple(expression),
        };
        let object = self.operand(object, stable && key_is_simple)?;
        if optional {
            let short = *self
                .f()
                .chains
                .last()
                .expect("an optional member is in a chain");
            self.jump(Op::JumpIfNullish, Some(object), short);
        }
        Ok(match key {
            Key::Name(name) => Place::Field(object, self.name_const(name)),
            Key::Computed(expression) => Place::Elem(object, self.operand(expression, stable)?),
            Key::Private(name) => Place::Private(object, self.private_register(name)),
        })
    }

    pub(super) fn get(&mut self, place: Place, dst: Reg) {
        match place {
            Place::Field(object, name) => self.emit(Op::GetField, &[dst, object, name]),
            Place::Elem(object, key) => self.emit(Op::GetElem, &[dst, object, key]),
            Place::Private(object, name) => self.emit(Op::GetPrivate, &[dst, object, name]),
            Place::Super(base, key, this) => self.emit(Op::GetSuper, &[dst, base, key, this]),
        }
    }

    pub(super) fn set(&mut self, place: Place, value: Reg) {
        match place {
            Place::Field(object, name) => self.emit(Op::SetField, &[object, name, value]),
            Place::Elem(object, key) => self.emit(Op::SetElem, &[object, key, value]),
            Place::Private(object, name) => self.emit(Op::SetPrivate, &[object, name, value]),
            Place::Super(base, key, this) => self.emit(Op::SetSuper, &[base, key, value, this]),
        }
    }

    /// The member an assignment or an update targets, evaluated once. When the member is
    /// read before it is written, a computed key is converted to a property key first.
    pub(super) fn target_place(
        &mut self,
        target: MemberExpression<'_, 'a>,
        reads: bool,
    ) -> Compiled<Place> {
        let (object, key, _) = member(target);
        let place = self.place(object, key, false, false)?;
        match (place, reads) {
            (Place::Elem(object, key), true) => {
                self.position(target.span());
                self.emit(Op::CheckCoercible, &[object, key]);
                self.emit(Op::ToPropertyKey, &[key, key]);
            }
            (Place::Super(_, key, _), true) => {
                self.position(target.span());
                self.emit(Op::ToPropertyKey, &[key, key]);
            }
            _ => {}
        }
        Ok(place)
    }

    #[inline(never)]
    fn template(&mut self, template: &TemplateLiteral<'a>, dst: Reg) -> Compiled {
        let mut quasis = template.quasis.iter().map(|quasi| {
            let cooked = quasi.cooked();
            cooked
                .expect("an untagged template has no invalid escape")
                .units()
        });
        let first = quasis.next().unwrap_or_default();
        self.load_string(&first, dst);
        for (expression, text) in template.expressions.iter().zip(quasis) {
            let part = self.value(expression)?;
            self.emit(Op::ToString, &[part, part]);
            self.emit(Op::Add, &[dst, dst, part]);
            if !text.is_empty() {
                self.load_string(&text, part);
                self.emit(Op::Add, &[dst, dst, part]);
            }
            self.f().b.top = part;
        }
        Ok(())
    }

    /// The key a property names, in UTF-16, or `None` when it is computed: a string
    /// literal's may have half a surrogate pair; a number's and a BigInt's text is charged
    /// before it is written.
    pub(super) fn literal_key(
        &mut self,
        key: &PropertyKey<'a>,
        computed: bool,
    ) -> Compiled<Option<Vec<u16>>> {
        Ok(match key {
            _ if computed => None,
            PropertyKey::StaticIdentifier(identifier) => Some(utf16(identifier.name)),
            PropertyKey::Expression(Expression::StringLiteral(literal)) => {
                Some(literal.value().units())
            }
            PropertyKey::Expression(Expression::NumericLiteral(literal)) => {
                let (text, work) = luna_js_num::number_text(number_of(literal), Form::Shortest);
                charge(self.rt, work, literal.span.start)?;
                Some(utf16(&text))
            }
            PropertyKey::Expression(Expression::BigIntLiteral(literal)) => {
                let limbs = bigint_of(self.rt, literal)?;
                let cost = crate::bigint::to_string_cost(limbs.len());
                charge(self.rt, cost, literal.span.start)?;
                Some(utf16(&crate::bigint::to_string(&limbs, 10)))
            }
            key => return self.unsupported("this property key", key.span()),
        })
    }

    #[inline(never)]
    fn object(&mut self, object: &ObjectExpression<'a>, dst: Reg) -> Compiled {
        let literal = self.temp();
        self.emit(Op::NewObject, &[literal]);
        for property in &object.properties {
            let property = match property {
                ObjectPropertyKind::ObjectProperty(property) => property,
                ObjectPropertyKind::SpreadProperty(spread) => {
                    let value = self.value(&spread.argument)?;
                    self.position(spread.span);
                    self.emit(Op::CopyDataProperties, &[literal, value, value, 0]);
                    self.f().b.top = literal + 1;
                    continue;
                }
            };
            let name = self.literal_key(&property.key, property.computed)?;
            let proto_setter = name.as_deref() == Some(&utf16("__proto__")[..])
                && !property.shorthand
                && !property.method
                && property.kind == PropertyKind::Init;
            if proto_setter {
                // Not a property: the literal's prototype, and the function is not named.
                let value = self.value(&property.value)?;
                self.emit(Op::SetLiteralProto, &[literal, value]);
                self.f().b.top = literal + 1;
                continue;
            }
            // A key that is computed is evaluated before the value.
            let key = match &name {
                Some(_) => None,
                None => {
                    let key = self.value(property.key.to_expression())?;
                    self.emit(Op::ToPropertyKey, &[key, key]);
                    Some(key)
                }
            };
            let value = self.temp();
            let called = name.as_deref().unwrap_or_default();
            let prefix = match property.kind {
                PropertyKind::Init => 0,
                PropertyKind::Get => 1,
                PropertyKind::Set => 2,
            };
            let named = match (&property.value, property.kind) {
                (Expression::FunctionExpression(function), kind)
                    if property.method || kind != PropertyKind::Init =>
                {
                    let prefix = ["", "get ", "set "][prefix as usize];
                    let called = [&utf16(prefix), called].concat();
                    let (method, span) = (CodeKind::Method, property.span);
                    self.function_object(function, method, &called, span, value)?;
                    self.emit(Op::SetHome, &[value, literal]);
                    true
                }
                (expression, _) => match key {
                    Some(key) => {
                        self.keyed(expression, key, value)?;
                        false
                    }
                    None => {
                        self.named(expression, called, value)?;
                        false
                    }
                },
            };
            if let (Some(key), true) = (key, named) {
                // A function defined under a computed key is named after the key.
                self.emit(Op::SetFunctionName, &[value, key, prefix]);
            }
            match (property.kind, name, key) {
                (PropertyKind::Init, Some(name), _) => {
                    let name = self.name_const_utf16(&name);
                    self.emit(Op::DefineField, &[literal, name, value]);
                }
                (PropertyKind::Init, None, Some(key)) => {
                    self.emit(Op::DefineElem, &[literal, key, value]);
                }
                (kind, name, key) => {
                    let key = match (name, key) {
                        (Some(name), _) => {
                            let key = self.temp();
                            self.load_string(&name, key);
                            key
                        }
                        (None, key) => key.expect("a computed key"),
                    };
                    let op = match kind {
                        PropertyKind::Get => Op::DefineGetter,
                        _ => Op::DefineSetter,
                    };
                    self.emit(op, &[literal, key, value]);
                }
            }
            self.f().b.top = literal + 1;
        }
        self.emit(Op::Move, &[dst, literal]);
        Ok(())
    }

    #[inline(never)]
    fn unary(&mut self, unary: &UnaryExpression<'a>, dst: Reg) -> Compiled {
        let op = match unary.operator {
            UnaryOperator::UnaryNegation => Op::Neg,
            UnaryOperator::UnaryPlus => Op::Plus,
            UnaryOperator::LogicalNot => Op::Not,
            UnaryOperator::BitwiseNot => Op::BitNot,
            UnaryOperator::Typeof => {
                // A name that resolves to nothing has the type "undefined".
                if let Expression::Identifier(identifier) = unary.argument.without_parentheses() {
                    let resolved = self.reference(identifier);
                    let name = resolved.name;
                    self.position(identifier.span);
                    self.branch(
                        resolved.found,
                        |c, object| c.emit(Op::ScopeGet, &[dst, object, name]),
                        |c| match resolved.var {
                            Var::Global(name) => c.emit(Op::GetGlobalOrUndefined, &[dst, name]),
                            _ => c.read_here(resolved, dst),
                        },
                    );
                    self.emit(Op::TypeOf, &[dst, dst]);
                    return Ok(());
                }
                Op::TypeOf
            }
            UnaryOperator::Void => {
                self.value(&unary.argument)?;
                self.emit(Op::LoadUndefined, &[dst]);
                return Ok(());
            }
            UnaryOperator::Delete => return self.delete(&unary.argument, dst),
        };
        let argument = self.operand(&unary.argument, true)?;
        self.position(unary.span);
        self.emit(op, &[dst, argument]);
        Ok(())
    }

    fn delete(&mut self, argument: &Expression<'a>, dst: Reg) -> Compiled {
        let argument = argument.without_parentheses();
        match argument {
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                let (object, key, _) = member(
                    argument
                        .as_member_expression()
                        .expect("a member expression"),
                );
                self.position(argument.span());
                let place = self.place(object, key, false, true)?;
                self.delete_place(place, dst);
            }
            Expression::Identifier(identifier) => {
                let resolved = self.reference(identifier);
                let name = resolved.name;
                self.branch(
                    resolved.found,
                    |c, object| c.emit(Op::ScopeDelete, &[dst, object, name]),
                    |c| match resolved.var {
                        Var::Global(name) => c.emit(Op::DeleteGlobal, &[dst, name]),
                        // A declared binding is never deleted.
                        _ => c.emit(Op::LoadFalse, &[dst]),
                    },
                );
            }
            // `delete a?.b`: the property, when the chain gets that far; else `true`.
            Expression::ChainExpression(chain)
                if !matches!(chain.expression, ChainElement::CallExpression(_)) =>
            {
                let element = chain.expression.as_member_expression();
                let (object, key, optional) = member(element.expect("a member expression"));
                let (short, end) = (self.label(), self.label());
                self.f().chains.push(short);
                let place = self.place(object, key, optional, true);
                self.f().chains.pop();
                let place = place?;
                self.position(chain.span);
                self.delete_place(place, dst);
                self.jump(Op::Jump, None, end);
                self.bind(short);
                self.emit(Op::LoadTrue, &[dst]);
                self.bind(end);
            }
            other => {
                self.value(other)?;
                self.emit(Op::LoadTrue, &[dst]);
            }
        }
        Ok(())
    }

    /// Deletes the property `place` names, into `dst`.
    fn delete_place(&mut self, place: Place, dst: Reg) {
        match place {
            Place::Super(..) => {
                let message = self.name_const("a property of super cannot be deleted");
                self.emit(Op::ThrowReferenceError, &[message]);
            }
            Place::Field(object, name) => self.emit(Op::DeleteField, &[dst, object, name]),
            Place::Elem(object, key) => self.emit(Op::DeleteElem, &[dst, object, key]),
            Place::Private(..) => unreachable!("the analysis refuses deleting a private name"),
        }
    }

    #[inline(never)]
    fn update(&mut self, update: &UpdateExpression<'a>, dst: Reg) -> Compiled {
        let op = match update.operator {
            UpdateOperator::Increment => Op::Inc,
            UpdateOperator::Decrement => Op::Dec,
        };
        let current = self.temp();
        let target = match &update.argument {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) => {
                let binding = self.reference(identifier);
                self.read(binding, current);
                Ok(binding)
            }
            SimpleAssignmentTarget::CallExpression(call) => {
                self.call_target(call)?;
                self.emit(Op::LoadUndefined, &[dst]);
                return Ok(());
            }
            target => match target.as_member_expression() {
                Some(target) => {
                    let place = self.target_place(target, true)?;
                    self.position(update.span);
                    self.get(place, current);
                    Err(place)
                }
                None => return self.unsupported("this update", update.span),
            },
        };
        // A prefix update gives the new value, a postfix one the old one as a number.
        let new = if update.prefix {
            self.emit(op, &[dst, current]);
            dst
        } else {
            self.emit(Op::ToNumeric, &[dst, current]);
            self.emit(op, &[current, dst]);
            current
        };
        match target {
            Ok(binding) => self.write(binding, new),
            Err(place) => self.set(place, new),
        }
        Ok(())
    }

    #[inline(never)]
    fn binary(&mut self, binary: &BinaryExpression<'a>, dst: Reg) -> Compiled {
        // `a + b + c` nests to the left as deep as it is long: its operators are compiled
        // in a loop, innermost first.
        let mut spine = vec![binary];
        while let Expression::BinaryExpression(inner) = &spine.last().expect("not empty").left {
            spine.push(inner);
        }
        let innermost = spine.last().expect("not empty");
        let scratch = (spine.len() > 1).then(|| self.temp());
        let mut left = self.operand(&innermost.left, is_simple(&innermost.right))?;
        for (index, node) in spine.iter().enumerate().rev() {
            let right = self.operand(&node.right, true)?;
            let result = if index == 0 {
                dst
            } else {
                scratch.expect("more than one operator")
            };
            self.position(node.span);
            self.emit(binary_op(node.operator), &[result, left, right]);
            left = result;
            if let Some(scratch) = scratch {
                self.f().b.top = scratch + 1;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn assign(&mut self, assignment: &AssignmentExpression<'a>, dst: Reg) -> Compiled {
        let operator = assignment.operator;
        let target = match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(identifier) => {
                Ok(self.reference(identifier))
            }
            AssignmentTarget::CallExpression(call) => {
                self.call_target(call)?;
                self.emit(Op::LoadUndefined, &[dst]);
                return Ok(());
            }
            target => match target.as_member_expression() {
                Some(target) => {
                    Err(self.target_place(target, operator != AssignmentOperator::Assign)?)
                }
                None => {
                    // A pattern: the value is the right side's.
                    self.expr(&assignment.right, dst)?;
                    let value = self.temp();
                    self.emit(Op::Move, &[value, dst]);
                    return self.assign_pattern(&assignment.left, value);
                }
            },
        };
        self.position(assignment.span);
        let name = match &assignment.left {
            // A name in parentheses does not name the function.
            AssignmentTarget::AssignmentTargetIdentifier(identifier)
                if identifier.span.start == assignment.span.start =>
            {
                identifier.name
            }
            _ => "",
        };
        let name = utf16(name);
        // Strict code may not create a global: whether there is one to assign is decided
        // before the right side runs, and the assignment throws after it.
        let mut unresolved = None;
        if let (Ok(binding), AssignmentOperator::Assign) = (&target, operator)
            && let (Var::Global(global), true) = (binding.var, self.f().strict)
            && let AssignmentTarget::AssignmentTargetIdentifier(identifier) = &assignment.left
        {
            let found = self.temp();
            let object = binding.found;
            self.branch(
                object,
                |c, _| c.emit(Op::LoadTrue, &[found]),
                |c| c.emit(Op::HasGlobal, &[found, global]),
            );
            unresolved = Some((found, format!("{} is not defined", identifier.name)));
        }
        if operator != AssignmentOperator::Assign {
            let current = if operator.is_logical() {
                dst
            } else {
                self.temp()
            };
            match target {
                Ok(binding) => self.read(binding, current),
                Err(place) => self.get(place, current),
            }
            if let Some(logical) = operator.to_logical_operator() {
                // The right side is evaluated, and assigned, only when the operator asks.
                let end = self.label();
                self.short_circuit(logical, dst, end);
                self.named(&assignment.right, &name, dst)?;
                self.position(assignment.span);
                self.store(target, dst);
                self.bind(end);
                return Ok(());
            }
            let right = self.operand(&assignment.right, true)?;
            let operator = operator
                .to_binary_operator()
                .expect("an arithmetic assignment");
            self.emit(binary_op(operator), &[dst, current, right]);
        } else {
            self.named(&assignment.right, &name, dst)?;
        }
        // The store fails where the assignment is, not where its right side ends.
        self.position(assignment.span);
        if let Some((found, message)) = unresolved {
            let resolved = self.label();
            self.jump(Op::JumpIfTrue, Some(found), resolved);
            let message = self.name_const(&message);
            self.emit(Op::ThrowReferenceError, &[message]);
            self.bind(resolved);
        }
        self.store(target, dst);
        Ok(())
    }

    /// A call as the target of an assignment, an update or a loop's head, which sloppy code
    /// allows: the call runs, then a `ReferenceError` is thrown, before anything is read or
    /// assigned.
    pub(super) fn call_target(&mut self, call: &CallExpression<'a>) -> Compiled {
        let mark = self.f().b.top;
        let value = self.temp();
        self.call(call, value)?;
        self.position(call.span);
        let message = self.name_const("invalid assignment left-hand side");
        self.emit(Op::ThrowReferenceError, &[message]);
        self.f().b.top = mark;
        Ok(())
    }

    fn store(&mut self, target: Result<super::Resolved, Place>, value: Reg) {
        match target {
            Ok(binding) => self.write(binding, value),
            Err(place) => self.set(place, value),
        }
    }

    /// `yield` and `yield*`. Resumed with `return()`, the generator returns from where the
    /// `yield` is, through the `finally` blocks and iterator closes around it.
    #[inline(never)]
    fn yield_expression(&mut self, expression: &YieldExpression<'a>, dst: Reg) -> Compiled {
        // The value sent in, and the register after it, how the generator was resumed.
        let sent = self.temp();
        self.temp();
        let (returning, after) = (self.label(), self.label());
        if self.f().kind == CodeKind::AsyncGenerator {
            return self.async_yield(expression, sent, dst);
        }
        if expression.delegate {
            let argument = expression.argument.as_ref().expect("yield* has an operand");
            let value = self.value(argument)?;
            let record = self.temp();
            self.temp();
            self.temp();
            self.position(expression.span);
            self.emit(Op::GetIterator, &[record, value]);
            self.emit(Op::LoadUndefined, &[sent]);
            self.emit(Op::LoadInt, &[sent + 1, 0]);
            let step = self.label();
            self.bind(step);
            self.position(expression.span);
            let (to_after, to_returning) = (
                crate::bytecode::Builder::to(after),
                crate::bytecode::Builder::to(returning),
            );
            self.emit(Op::YieldStar, &[dst, record, sent, to_after, to_returning]);
            self.emit(Op::YieldResult, &[sent, dst]);
            self.jump(Op::Jump, None, step);
            self.bind(returning);
            self.leave_function(dst);
        } else {
            let value = match &expression.argument {
                Some(argument) => self.value(argument)?,
                None => {
                    let value = self.temp();
                    self.emit(Op::LoadUndefined, &[value]);
                    value
                }
            };
            self.emit(Op::Yield, &[sent, value]);
            self.position(expression.span);
            self.jump(Op::ResumeAbrupt, Some(sent), returning);
            self.emit(Op::Move, &[dst, sent]);
            self.jump(Op::Jump, None, after);
            self.bind(returning);
            self.leave_function(sent);
        }
        self.bind(after);
        Ok(())
    }

    /// Awaits the value in `value`, its result in `dst`: a rejection throws at the `await`.
    pub(super) fn emit_await(&mut self, value: Reg, dst: Reg) {
        let sent = self.temp();
        self.temp();
        self.emit(Op::Await, &[sent, value]);
        // An `await` is never resumed with `return`.
        let next = self.label();
        self.jump(Op::ResumeAbrupt, Some(sent), next);
        self.bind(next);
        self.emit(Op::Move, &[dst, sent]);
    }

    /// AsyncIteratorClose after a normal completion, for the record in `record`: its
    /// `return` called and awaited, and its result checked.
    pub(super) fn async_close(&mut self, record: Reg) {
        let (result, skip) = (self.temp(), self.label());
        self.emit(Op::AsyncCloseCall, &[result, record, Builder::to(skip)]);
        self.emit_await(result, result);
        self.emit(Op::CheckObject, &[result]);
        self.bind(skip);
    }

    /// `yield` and `yield*` in an async generator: a value is awaited before it is
    /// yielded, and so is a value the generator is resumed with to return.
    fn async_yield(&mut self, expression: &YieldExpression<'a>, sent: Reg, dst: Reg) -> Compiled {
        let (returning, after) = (self.label(), self.label());
        if !expression.delegate {
            let value = match &expression.argument {
                Some(argument) => self.value(argument)?,
                None => {
                    let value = self.temp();
                    self.emit(Op::LoadUndefined, &[value]);
                    value
                }
            };
            self.position(expression.span);
            self.emit_await(value, value);
            self.emit(Op::AsyncYield, &[sent, value]);
            self.jump(Op::ResumeAbrupt, Some(sent), returning);
            self.emit(Op::Move, &[dst, sent]);
            self.jump(Op::Jump, None, after);
            self.bind(returning);
            self.emit_await(sent, sent);
            self.leave_function(sent);
            self.bind(after);
            return Ok(());
        }
        let argument = expression.argument.as_ref().expect("yield* has an operand");
        let value = self.value(argument)?;
        let record = self.temp();
        self.temp();
        self.temp();
        self.position(expression.span);
        self.emit(Op::GetAsyncIterator, &[record, value]);
        self.emit(Op::LoadUndefined, &[sent]);
        self.emit(Op::LoadInt, &[sent + 1, 0]);
        let (step, unwrap, unwrap_end, unwrap_threw) =
            (self.label(), self.label(), self.label(), self.label());
        let (no_throw, no_return, done) = (self.label(), self.label(), self.label());
        self.bind(step);
        self.position(expression.span);
        let (no_throw_to, no_return_to) = (Builder::to(no_throw), Builder::to(no_return));
        self.emit(
            Op::YieldStarCall,
            &[dst, record, sent, no_throw_to, no_return_to],
        );
        self.emit_await(dst, dst);
        let (done_to, returning_to) = (Builder::to(done), Builder::to(returning));
        self.emit(Op::YieldStarResult, &[dst, sent, done_to, returning_to]);
        self.emit(Op::AsyncYield, &[sent, dst]);
        self.jump(Op::JumpIfReturned, Some(sent), unwrap);
        self.jump(Op::Jump, None, step);
        // A value to return with is awaited; a rejection becomes a throw to pass on.
        self.bind(unwrap);
        self.emit_await(sent, sent);
        self.bind(unwrap_end);
        self.jump(Op::Jump, None, step);
        self.bind(unwrap_threw);
        self.f().b.handler(unwrap, unwrap_end, unwrap_threw, sent);
        self.emit(Op::LoadInt, &[sent + 1, 1]);
        self.jump(Op::Jump, None, step);
        // The inner iterator has no `throw`: it is closed, and the protocol is broken.
        self.bind(no_throw);
        self.async_close(record);
        let message = self.name_const("the iterator yield* delegates to has no throw method");
        self.emit(Op::ThrowTypeError, &[message]);
        // It has no `return`: the generator returns the value, awaited.
        self.bind(no_return);
        self.emit_await(sent, sent);
        self.leave_function(sent);
        self.bind(returning);
        self.emit_await(dst, dst);
        self.leave_function(dst);
        self.bind(done);
        Ok(())
    }
}

/// The Number a numeric literal spells, read from its source text by `luna-js-num`.
fn number_of(literal: &crate::syntax::ast::NumericLiteral) -> f64 {
    luna_js_num::parse_literal(literal.raw)
}

/// Charges the fuel `ops` limb operations of the compile's own cost; the compile stops at
/// `offset` when the fuel left does not pay for them.
fn charge(rt: &mut Runtime, ops: u64, offset: u32) -> Result<(), SyntaxError> {
    rt.charge(ops / LIMB_OPS_PER_UNIT).map_err(|stopped| {
        let why = stopped.terminated.expect("a charge fails only at a limit");
        SyntaxError::stopped(why, offset)
    })
}

/// The limbs a BigInt literal spells, read from its source text by `luna-js-num`; reading
/// them is charged before it is done.
fn bigint_of(
    rt: &mut Runtime,
    literal: &crate::syntax::ast::BigIntLiteral,
) -> Result<crate::bigint::Limbs, SyntaxError> {
    let units = literal.raw.trim_end_matches('n').as_bytes();
    let too_large = || {
        SyntaxError::new(
            "the BigInt literal is larger than 2^20 bits",
            literal.span.start,
        )
    };
    let text = luna_js_num::integer_text(units, true)
        .filter(|text| text.whole)
        .ok_or_else(too_large)?;
    let (radix, significant) = (text.radix, text.significant());
    if crate::bigint::too_many_digits(radix, significant) {
        return Err(too_large());
    }
    let cost = crate::bigint::from_digits_cost(radix, significant);
    charge(rt, cost, literal.span.start)?;
    let digits = text.digits();
    crate::bigint::from_digits(radix, &digits).map_err(|_| too_large())
}

/// The compiled pattern of a regular-expression literal: what each evaluation of it makes a
/// new `RegExp` of. A pattern or flags that make none are an early `SyntaxError` at the code
/// unit where they are wrong.
fn regexp_of(
    rt: &mut Runtime,
    source: &crate::bytecode::Source,
    literal: &RegExpLiteral,
) -> Result<crate::heap::Ref<crate::builtins::regexp::Pattern>, SyntaxError> {
    let flags = literal.flags;
    let start = literal.span.start + 1;
    let body = source.units(start, start + literal.pattern.len() as u32);
    let pattern = crate::string::JsString::from_utf16(&mut rt.heap, &body);
    let flag_text = rt.string(flags);
    let compiled = rt
        .compile_pattern(&pattern, &flag_text)
        .map_err(|stopped| {
            let why = stopped.terminated.expect("a compile stops only at a limit");
            SyntaxError::stopped(why, literal.span.start)
        })?;
    compiled.map_err(|invalid| {
        // The byte of the source where the code unit the error names starts.
        let from = match invalid.in_flags {
            true => start + literal.pattern.len() as u32 + 1,
            false => start,
        };
        let offset = source.byte_of_unit(from, invalid.error.position);
        let message = format!("invalid regular expression: {}", invalid.error.message);
        SyntaxError::new(message, offset)
    })
}
