//! Expressions.

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::operator::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

use super::{Compiled, Compiler, Var};
use crate::bytecode::{Op, Reg};
use crate::interp::number_to_string;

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
    pub(super) fn expr_into_binding(&mut self, e: &Expression<'a>, dst: Reg) -> Compiled {
        if writes_result_last(e) {
            return self.expr(e, dst);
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
            Expression::NumericLiteral(literal) => self.load_number(literal.value, dst),
            Expression::StringLiteral(literal) => {
                let units: Vec<u16> = literal.value.encode_utf16().collect();
                self.load_string(&units, dst);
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
            other => return self.unsupported(expression_name(other), other.span()),
        }
        Ok(())
    }

    /// After the left operand of a logical operator is in `value`: leaves for `end` when
    /// the operator does not evaluate its right operand.
    fn short_circuit(&mut self, operator: LogicalOperator, value: Reg, end: super::Label) {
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
            None => {
                self.expr(&call.callee, callee)?;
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
        let first = self.arguments(&call.arguments)?;
        self.position(call.span);
        self.emit(
            Op::Call,
            &[dst, callee, this, first, call.arguments.len() as u32],
        );
        Ok(())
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

    fn set(&mut self, place: Place, value: Reg) {
        match place {
            Place::Field(object, name) => self.emit(Op::SetField, &[object, name, value]),
            Place::Elem(object, key) => self.emit(Op::SetElem, &[object, key, value]),
        }
    }

    /// The member an assignment or an update targets, evaluated once. When the member is
    /// read before it is written, a computed key is converted to a property key first.
    fn target_place(&mut self, target: &MemberExpression<'a>, reads: bool) -> Compiled<Place> {
        let Some((object, key, _)) = member(target) else {
            return self.unsupported("a private name", target.span());
        };
        let place = self.place(object, key, false, false)?;
        if let (Place::Elem(_, key), true) = (place, reads) {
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
            if property.kind != PropertyKind::Init || property.method {
                return self.unsupported("a method or an accessor", property.span);
            }
            let name = match &property.key {
                _ if property.computed => None,
                PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
                PropertyKey::StringLiteral(literal) => Some(String::from_utf16_lossy(
                    &literal.value.encode_utf16().collect::<Vec<_>>(),
                )),
                PropertyKey::NumericLiteral(literal) => Some(number_to_string(literal.value)),
                key => return self.unsupported("this property key", key.span()),
            };
            match name {
                Some(name) => {
                    let name = self.name_const(&name);
                    let value = self.value(&property.value)?;
                    self.emit(Op::DefineField, &[literal, name, value]);
                }
                None => {
                    let key = self.value(property.key.to_expression())?;
                    self.emit(Op::ToPropertyKey, &[key, key]);
                    let value = self.value(&property.value)?;
                    self.emit(Op::DefineElem, &[literal, key, value]);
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
                self.expr(&assignment.right, dst)?;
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
            self.expr(&assignment.right, dst)?;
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

/// What an expression the compiler does not take yet is called.
fn expression_name(e: &Expression) -> &'static str {
    match e {
        Expression::BigIntLiteral(_) => "a BigInt",
        Expression::RegExpLiteral(_) => "a regular expression",
        Expression::ClassExpression(_) => "a class",
        Expression::TaggedTemplateExpression(_) => "a tagged template",
        Expression::YieldExpression(_) => "a generator",
        Expression::AwaitExpression(_) => "an async function",
        Expression::ImportExpression(_) => "a module's syntax",
        Expression::Super(_) => "super",
        Expression::PrivateInExpression(_) | Expression::PrivateFieldExpression(_) => {
            "a private name"
        }
        Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => "a function",
        Expression::NewExpression(_) => "new",
        _ => "this syntax",
    }
}
