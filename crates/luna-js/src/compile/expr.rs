//! Expressions.

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::operator::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

use super::{Compiled, Compiler, Var, utf16};
use crate::bytecode::{CodeKind, Op, Reg};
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
        e,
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
        e,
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
}

fn member<'a, 'b>(
    member: &'b MemberExpression<'a>,
) -> Option<(&'b Expression<'a>, Key<'a, 'b>, bool)> {
    match member {
        MemberExpression::StaticMemberExpression(m) => {
            Some((&m.object, Key::Name(m.property.name.as_str()), m.optional))
        }
        MemberExpression::ComputedMemberExpression(m) => {
            Some((&m.object, Key::Computed(&m.expression), m.optional))
        }
        MemberExpression::PrivateFieldExpression(_) => None,
    }
}

/// A member being read or written: the object's register, and the key's as a constant or
/// a register.
#[derive(Clone, Copy)]
pub(super) enum Place {
    Field(Reg, u32),
    Elem(Reg, Reg),
}

impl<'a> Compiler<'a, '_> {
    /// Compiles `e` so that its value ends in `dst`.
    pub(super) fn expr(&mut self, e: &Expression<'a>, dst: Reg) -> Compiled {
        self.enter(e.span())?;
        let mark = self.f().b.top;
        let compiled = self.expr_inner(e, dst);
        self.f().b.top = mark;
        self.leave();
        compiled
    }

    /// Compiles `e` into a new temporary.
    pub(super) fn value(&mut self, e: &Expression<'a>) -> Compiled<Reg> {
        let dst = self.temp();
        self.expr(e, dst)?;
        Ok(dst)
    }

    /// A register holding the value of `e`: the binding's own when `e` names one that
    /// lives in a register and `stable` says nothing evaluated before the value is used
    /// can assign to it.
    pub(super) fn operand(&mut self, e: &Expression<'a>, stable: bool) -> Compiled<Reg> {
        if stable
            && let Expression::Identifier(identifier) = e
            && let resolved = self.reference(identifier)
            && let Var::Reg(register) = resolved.var
            && !resolved.check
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
                let units: Vec<u16> = literal.value.encode_utf16().collect();
                self.load_string(&units, dst);
            }
            Expression::RegExpLiteral(literal) => {
                let pattern = regexp_of(self.rt, literal)?;
                let constant = self
                    .f()
                    .b
                    .constant(crate::bytecode::Constant::Value(pattern.into()));
                self.emit(Op::NewRegExp, &[dst, constant]);
            }
            Expression::TemplateLiteral(template) => self.template(template, dst)?,
            Expression::Identifier(identifier) => {
                let resolved = self.reference(identifier);
                self.position(identifier.span);
                self.read(resolved, dst);
            }
            Expression::ThisExpression(_) => self.emit(Op::LoadThis, &[dst]),
            Expression::ArrayExpression(array) => {
                let literal = self.temp();
                self.emit(Op::NewArray, &[literal]);
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::Elision(_) => self.emit(Op::ArrayHole, &[literal]),
                        ArrayExpressionElement::SpreadElement(spread) => {
                            return self.unsupported("spread", spread.span);
                        }
                        _ => {
                            let value = self.value(element.to_expression())?;
                            self.emit(Op::ArrayPush, &[literal, value]);
                            self.f().b.top = literal + 1;
                        }
                    }
                }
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
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                let (object, key, optional) =
                    member(e.to_member_expression()).expect("not a private field");
                let place = self.place(object, key, optional, true)?;
                self.position(e.span());
                self.get(place, dst);
            }
            Expression::ChainExpression(chain) => {
                let (short, end) = (self.label(), self.label());
                self.f().chains.push(short);
                let compiled = match &chain.expression {
                    ChainElement::CallExpression(call) => self.call(call, dst),
                    ChainElement::TSNonNullExpression(non_null) => {
                        self.unsupported("TypeScript", non_null.span)
                    }
                    element => match member(element.to_member_expression()) {
                        Some((object, key, optional)) => {
                            let place = self.place(object, key, optional, true)?;
                            self.position(chain.span);
                            self.get(place, dst);
                            Ok(())
                        }
                        None => self.unsupported("a private name", chain.span),
                    },
                };
                self.f().chains.pop();
                compiled?;
                self.jump(Op::Jump, None, end);
                self.bind(short);
                self.emit(Op::LoadUndefined, &[dst]);
                self.bind(end);
            }
            Expression::CallExpression(call) => self.call(call, dst)?,
            Expression::NewExpression(new) => {
                let callee = self.value(&new.callee)?;
                let first = self.arguments(&new.arguments)?;
                self.position(new.span);
                let count = new.arguments.len() as u32;
                self.emit(Op::Construct, &[dst, callee, first, count]);
                self.name_callee(&new.callee);
            }
            Expression::NewTarget(_) => self.emit(Op::LoadNewTarget, &[dst]),
            Expression::FunctionExpression(function) => {
                self.function_object(function, CodeKind::Function, &[], function.span, dst)?;
            }
            Expression::ArrowFunctionExpression(arrow) => self.arrow(arrow, &[], dst)?,
            other => return self.unsupported(expression_name(other), other.span()),
        }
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
        let (callee, this, first) = self.call_parts(call)?;
        self.position(call.span);
        let count = call.arguments.len() as u32;
        self.emit(Op::Call, &[dst, callee, this, first, count]);
        self.name_callee(&call.callee);
        Ok(())
    }

    /// Records what the call just emitted calls, when `callee` names it: a name or a
    /// member with a name.
    pub(super) fn name_callee(&mut self, callee: &Expression<'a>) {
        let name = match callee {
            Expression::Identifier(identifier) => identifier.name.as_str(),
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => return,
        };
        let name = self.name_const(name);
        self.f().b.name_callee(name);
    }

    /// Evaluates what a call calls, its `this` and its arguments: their registers, the
    /// arguments' being the first of as many as there are.
    pub(super) fn call_parts(&mut self, call: &CallExpression<'a>) -> Compiled<(Reg, Reg, Reg)> {
        let (callee, this) = (self.temp(), self.temp());
        match call.callee.as_member_expression().map(member) {
            // A method call: the object is `this`.
            Some(Some((object, key, optional))) => {
                let place = self.place(object, key, optional, false)?;
                let (Place::Field(object, _) | Place::Elem(object, _)) = place;
                self.emit(Op::Move, &[this, object]);
                self.position(call.callee.span());
                self.get(place, callee);
            }
            Some(None) => return self.unsupported("a private name", call.span),
            None => match &call.callee {
                // `(a?.b)()`: the chain ends before the call, and `a` is still `this`.
                Expression::ChainExpression(chain)
                    if let Some(Some((object, key, optional))) =
                        chain.expression.as_member_expression().map(member) =>
                {
                    let (short, end) = (self.label(), self.label());
                    self.emit(Op::LoadUndefined, &[this]);
                    self.f().chains.push(short);
                    let place = self.place(object, key, optional, false);
                    self.f().chains.pop();
                    let place = place?;
                    let (Place::Field(object, _) | Place::Elem(object, _)) = place;
                    self.emit(Op::Move, &[this, object]);
                    self.position(chain.span);
                    self.get(place, callee);
                    self.jump(Op::Jump, None, end);
                    self.bind(short);
                    self.emit(Op::LoadUndefined, &[callee]);
                    self.bind(end);
                }
                _ => {
                    self.expr(&call.callee, callee)?;
                    self.emit(Op::LoadUndefined, &[this]);
                }
            },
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
        let first = self.arguments(&call.arguments)?;
        Ok((callee, this, first))
    }

    /// Evaluates the arguments of a call into registers that follow each other, and
    /// returns the first.
    fn arguments(&mut self, arguments: &[Argument<'a>]) -> Compiled<Reg> {
        let first = self.f().b.top;
        for argument in arguments {
            let Some(argument) = argument.as_expression() else {
                return self.unsupported("spread", argument.span());
            };
            let register = self.temp();
            self.expr(argument, register)?;
        }
        Ok(first)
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
        let key_is_simple = match &key {
            Key::Name(_) => true,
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
        })
    }

    fn get(&mut self, place: Place, dst: Reg) {
        match place {
            Place::Field(object, name) => self.emit(Op::GetField, &[dst, object, name]),
            Place::Elem(object, key) => self.emit(Op::GetElem, &[dst, object, key]),
        }
    }

    pub(super) fn set(&mut self, place: Place, value: Reg) {
        match place {
            Place::Field(object, name) => self.emit(Op::SetField, &[object, name, value]),
            Place::Elem(object, key) => self.emit(Op::SetElem, &[object, key, value]),
        }
    }

    /// The member an assignment or an update targets, evaluated once. When the member is
    /// read before it is written, a computed key is converted to a property key first.
    pub(super) fn target_place(
        &mut self,
        target: &MemberExpression<'a>,
        reads: bool,
    ) -> Compiled<Place> {
        let Some((object, key, _)) = member(target) else {
            return self.unsupported("a private name", target.span());
        };
        let place = self.place(object, key, false, false)?;
        if let (Place::Elem(object, key), true) = (place, reads) {
            self.position(target.span());
            self.emit(Op::CheckCoercible, &[object, key]);
            self.emit(Op::ToPropertyKey, &[key, key]);
        }
        Ok(place)
    }

    fn template(&mut self, template: &TemplateLiteral<'a>, dst: Reg) -> Compiled {
        let mut quasis = template.quasis.iter().map(|quasi| {
            let cooked = quasi
                .value
                .cooked
                .expect("an untagged template has no invalid escape");
            cooked.encode_utf16().collect::<Vec<u16>>()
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

    fn object(&mut self, object: &ObjectExpression<'a>, dst: Reg) -> Compiled {
        let literal = self.temp();
        self.emit(Op::NewObject, &[literal]);
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return self.unsupported("spread", property.span());
            };
            // The key in UTF-16: a string literal's may have half a surrogate pair.
            let name: Option<Vec<u16>> = match &property.key {
                _ if property.computed => None,
                PropertyKey::StaticIdentifier(identifier) => Some(utf16(identifier.name.as_str())),
                PropertyKey::StringLiteral(literal) => Some(literal.value.encode_utf16().collect()),
                PropertyKey::NumericLiteral(literal) => {
                    let (text, work) = luna_js_num::number_text(number_of(literal), Form::Shortest);
                    charge(self.rt, work, literal.span.start)?;
                    Some(utf16(&text))
                }
                PropertyKey::BigIntLiteral(literal) => {
                    let limbs = bigint_of(self.rt, literal)?;
                    // Its text is charged before it is written.
                    let cost = crate::bigint::to_string_cost(limbs.len());
                    charge(self.rt, cost, literal.span.start)?;
                    Some(utf16(&crate::bigint::to_string(&limbs, 10)))
                }
                key => return self.unsupported("this property key", key.span()),
            };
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
            match (&property.value, property.kind) {
                (Expression::FunctionExpression(function), kind)
                    if property.method || kind != PropertyKind::Init =>
                {
                    let prefix = match kind {
                        PropertyKind::Init => "",
                        PropertyKind::Get => "get ",
                        PropertyKind::Set => "set ",
                    };
                    let called = [&utf16(prefix), called].concat();
                    let (method, span) = (CodeKind::Method, property.span);
                    self.function_object(function, method, &called, span, value)?;
                }
                (expression, _) => self.named(expression, called, value)?,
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

    fn unary(&mut self, unary: &UnaryExpression<'a>, dst: Reg) -> Compiled {
        let op = match unary.operator {
            UnaryOperator::UnaryNegation => Op::Neg,
            UnaryOperator::UnaryPlus => Op::Plus,
            UnaryOperator::LogicalNot => Op::Not,
            UnaryOperator::BitwiseNot => Op::BitNot,
            UnaryOperator::Typeof => {
                // A name that resolves to nothing has the type "undefined".
                if let Expression::Identifier(identifier) = &unary.argument
                    && let Var::Global(name) = self.reference(identifier).var
                {
                    self.emit(Op::GetGlobalOrUndefined, &[dst, name]);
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
        match argument {
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                let (object, key, _) =
                    member(argument.to_member_expression()).expect("not a private field");
                self.position(argument.span());
                match self.place(object, key, false, true)? {
                    Place::Field(object, name) => self.emit(Op::DeleteField, &[dst, object, name]),
                    Place::Elem(object, key) => self.emit(Op::DeleteElem, &[dst, object, key]),
                }
            }
            Expression::Identifier(identifier) => match self.reference(identifier).var {
                Var::Global(name) => self.emit(Op::DeleteGlobal, &[dst, name]),
                // A declared binding is never deleted.
                _ => self.emit(Op::LoadFalse, &[dst]),
            },
            Expression::ChainExpression(chain) => {
                return self.unsupported("delete of an optional chain", chain.span);
            }
            other => {
                self.value(other)?;
                self.emit(Op::LoadTrue, &[dst]);
            }
        }
        Ok(())
    }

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

    fn assign(&mut self, assignment: &AssignmentExpression<'a>, dst: Reg) -> Compiled {
        let operator = assignment.operator;
        let target = match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(identifier) => {
                Ok(self.reference(identifier))
            }
            target => match target.as_member_expression() {
                Some(target) => {
                    Err(self.target_place(target, operator != AssignmentOperator::Assign)?)
                }
                None => return self.unsupported("destructuring", assignment.span),
            },
        };
        self.position(assignment.span);
        let name = match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(identifier) => identifier.name.as_str(),
            _ => "",
        };
        let name = utf16(name);
        if let (Ok(binding), AssignmentOperator::Assign) = (&target, operator)
            && let (Var::Global(global), true) = (binding.var, self.f().strict)
        {
            // Strict code may not create a global: whether there is one to assign is
            // decided before the right side runs.
            self.emit(Op::CheckGlobal, &[global]);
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
        self.store(target, dst);
        Ok(())
    }

    fn store(&mut self, target: Result<super::Resolved, Place>, value: Reg) {
        match target {
            Ok(binding) => self.write(binding, value),
            Err(place) => self.set(place, value),
        }
    }
}

/// The Number a numeric literal spells, read from its source text by `luna-js-num`.
fn number_of(literal: &oxc_ast::ast::NumericLiteral) -> f64 {
    match &literal.raw {
        Some(raw) => luna_js_num::parse_literal(raw),
        None => literal.value,
    }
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
    literal: &oxc_ast::ast::BigIntLiteral,
) -> Result<crate::bigint::Limbs, SyntaxError> {
    let raw = literal.raw.as_deref().unwrap_or(literal.value.as_str());
    let units = raw.trim_end_matches('n').as_bytes();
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
    literal: &RegExpLiteral,
) -> Result<crate::heap::Ref<crate::builtins::regexp::Pattern>, SyntaxError> {
    let text = literal.regex.pattern.text.as_str();
    let raw = literal.raw.as_deref().unwrap_or_default();
    let flags = &raw[raw.rfind('/').map_or(raw.len(), |slash| slash + 1)..];
    let (source, flag_text) = (rt.string(text), rt.string(flags));
    let start = literal.span.start + 1;
    let compiled = rt.compile_pattern(&source, &flag_text).map_err(|stopped| {
        let why = stopped.terminated.expect("a compile stops only at a limit");
        SyntaxError::stopped(why, literal.span.start)
    })?;
    compiled.map_err(|invalid| {
        // The byte of the source where the code unit the error names starts.
        let byte = |text: &str, unit: usize| {
            let mut units = 0;
            let found = text.char_indices().find(|(_, c)| {
                units += c.len_utf16();
                units > unit
            });
            found.map_or(text.len(), |(at, _)| at) as u32
        };
        let offset = match invalid.in_flags {
            true => start + text.len() as u32 + 1 + byte(flags, invalid.error.position),
            false => start + byte(text, invalid.error.position),
        };
        let message = format!("invalid regular expression: {}", invalid.error.message);
        SyntaxError::new(message, offset)
    })
}

/// What an expression the compiler does not take yet is called.
fn expression_name(e: &Expression) -> &'static str {
    match e {
        Expression::ClassExpression(_) => "a class",
        Expression::TaggedTemplateExpression(_) => "a tagged template",
        Expression::YieldExpression(_) => "a generator",
        Expression::AwaitExpression(_) => "an async function",
        Expression::ImportExpression(_) => "a module's syntax",
        Expression::Super(_) => "super",
        Expression::PrivateInExpression(_) | Expression::PrivateFieldExpression(_) => {
            "a private name"
        }
        _ => "this syntax",
    }
}
