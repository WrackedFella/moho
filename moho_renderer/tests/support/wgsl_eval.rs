//! Runs a WGSL function on the CPU, over naga's parsed module, so a test can check the
//! shader's own maths instead of a copy of it.
//!
//! Supports float vectors, `u32` and `bool` scalars, straight-line code (`let`, `var`,
//! `return`, `select`) and the math functions in `math`. Anything else panics naming it.

use naga::{
    Arena, BinaryOperator, Expression, Function, Handle, Literal, LocalVariable, MathFunction,
    Statement, SwizzleComponent, UnaryOperator, VectorSize,
};
use std::collections::HashMap;

/// A value a function takes or returns: a float scalar or vector, a `u32` or a `bool`.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Float(Vec<f32>),
    Uint(u32),
    Bool(bool),
}

impl Value {
    pub fn floats(components: &[f32]) -> Self {
        Self::Float(components.to_vec())
    }

    /// The components of a float value.
    pub fn as_floats(&self) -> &[f32] {
        match self {
            Self::Float(v) => v,
            other => panic!("{other:?} is not a float value"),
        }
    }
}

pub struct WgslEval {
    module: naga::Module,
}

/// One call: its arguments, the expressions emitted so far and the local variables.
struct Frame<'a> {
    function: Option<&'a Function>,
    args: &'a [Value],
    emitted: HashMap<Handle<Expression>, Value>,
    locals: HashMap<Handle<LocalVariable>, Value>,
}

impl WgslEval {
    pub fn parse(source: &str) -> Self {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        Self { module }
    }

    /// How many parameters the function `name` takes.
    pub fn arity(&self, name: &str) -> usize {
        self.function(name).arguments.len()
    }

    /// Run the function `name` on `args` and return what it returns.
    pub fn call(&self, name: &str, args: &[Value]) -> Value {
        let function = self.function(name);
        assert_eq!(
            function.arguments.len(),
            args.len(),
            "{name}: wrong argument count"
        );
        self.invoke(function, args)
            .unwrap_or_else(|| panic!("{name} returned nothing"))
    }

    /// Run `function` on `args`; what it returns, if anything.
    fn invoke(&self, function: &Function, args: &[Value]) -> Option<Value> {
        let mut frame = Frame {
            function: Some(function),
            args,
            emitted: HashMap::new(),
            locals: HashMap::new(),
        };
        self.run(&function.body, &mut frame)
    }

    fn function(&self, name: &str) -> &Function {
        let found = self
            .module
            .functions
            .iter()
            .find(|(_, f)| f.name.as_deref() == Some(name));
        found
            .unwrap_or_else(|| panic!("the shader has no function {name}"))
            .1
    }

    fn run(&self, block: &naga::Block, frame: &mut Frame) -> Option<Value> {
        let function = frame.function.expect("a call has a function");
        for statement in block {
            match statement {
                Statement::Emit(range) => {
                    for handle in range.clone() {
                        let value = self.eval(&function.expressions, handle, frame);
                        frame.emitted.insert(handle, value);
                    }
                }
                Statement::Store { pointer, value } => {
                    let Expression::LocalVariable(local) = function.expressions[*pointer] else {
                        panic!(
                            "store to {:?} is unsupported",
                            function.expressions[*pointer]
                        );
                    };
                    let value = self.eval(&function.expressions, *value, frame);
                    frame.locals.insert(local, value);
                }
                Statement::Call {
                    function: callee,
                    arguments,
                    result: Some(result),
                } => {
                    let args: Vec<Value> = arguments
                        .iter()
                        .map(|a| self.eval(&function.expressions, *a, frame))
                        .collect();
                    let returned = self.invoke(&self.module.functions[*callee], &args);
                    let value = returned.expect("a call that is used returns a value");
                    frame.emitted.insert(*result, value);
                }
                Statement::Block(inner) => {
                    if let Some(value) = self.run(inner, frame) {
                        return Some(value);
                    }
                }
                Statement::Return { value: Some(value) } => {
                    return Some(self.eval(&function.expressions, *value, frame));
                }
                other => panic!("statement {other:?} is unsupported"),
            }
        }
        None
    }

    /// A math function call or a conversion to float, over its evaluated operands.
    fn eval_applied(
        &self,
        arena: &Arena<Expression>,
        expression: &Expression,
        frame: &mut Frame,
    ) -> Value {
        match expression {
            Expression::Math {
                fun,
                arg,
                arg1,
                arg2,
                ..
            } => {
                let args: Vec<Value> = [Some(*arg), *arg1, *arg2]
                    .into_iter()
                    .flatten()
                    .map(|a| self.eval(arena, a, frame))
                    .collect();
                math(*fun, &args)
            }
            Expression::As {
                expr,
                kind: naga::ScalarKind::Float,
                convert: Some(_),
            } => match self.eval(arena, *expr, frame) {
                Value::Uint(v) => Value::floats(&[v as f32]),
                other => panic!("conversion of {other:?} is unsupported"),
            },
            other => panic!("expression {other:?} is unsupported"),
        }
    }

    fn eval(
        &self,
        arena: &Arena<Expression>,
        handle: Handle<Expression>,
        frame: &mut Frame,
    ) -> Value {
        if let Some(value) = frame.emitted.get(&handle) {
            return value.clone();
        }
        macro_rules! sub {
            ($h:expr) => {
                self.eval(arena, $h, frame)
            };
        }
        match &arena[handle] {
            Expression::Literal(Literal::F32(v)) => Value::floats(&[*v]),
            Expression::Literal(Literal::AbstractFloat(v)) => Value::floats(&[*v as f32]),
            Expression::Literal(Literal::U32(v)) => Value::Uint(*v),
            Expression::Literal(Literal::Bool(v)) => Value::Bool(*v),
            Expression::FunctionArgument(i) => frame.args[*i as usize].clone(),
            Expression::Constant(c) => {
                let init = self.module.constants[*c].init;
                let mut empty = Frame {
                    function: None,
                    args: &[],
                    emitted: HashMap::new(),
                    locals: HashMap::new(),
                };
                self.eval(&self.module.global_expressions, init, &mut empty)
            }
            Expression::Splat { size, value } => {
                let v = sub!(*value).as_floats()[0];
                Value::Float(vec![v; lanes(*size)])
            }
            Expression::Compose { components, .. } => {
                let parts: Vec<Value> = components.iter().map(|c| sub!(*c)).collect();
                Value::Float(
                    parts
                        .iter()
                        .flat_map(|p| p.as_floats().iter().copied())
                        .collect(),
                )
            }
            Expression::ZeroValue(ty) => match &self.module.types[*ty].inner {
                naga::TypeInner::Vector { size, .. } => Value::Float(vec![0.0; lanes(*size)]),
                naga::TypeInner::Scalar(_) => Value::floats(&[0.0]),
                other => panic!("zero value of {other:?} is unsupported"),
            },
            Expression::AccessIndex { base, index } => {
                Value::floats(&[sub!(*base).as_floats()[*index as usize]])
            }
            Expression::Swizzle {
                size,
                vector,
                pattern,
            } => {
                let v = sub!(*vector);
                let pick = |c: SwizzleComponent| v.as_floats()[c as usize];
                Value::Float(pattern[..lanes(*size)].iter().map(|c| pick(*c)).collect())
            }
            Expression::Load { pointer } => {
                let Expression::LocalVariable(local) = arena[*pointer] else {
                    panic!("load from {:?} is unsupported", arena[*pointer]);
                };
                let stored = frame.locals.get(&local).cloned();
                stored.unwrap_or_else(|| {
                    let function = frame.function.expect("a local belongs to a function");
                    let init = function.local_variables[local]
                        .init
                        .expect("a local is stored before it is read");
                    self.eval(&function.expressions, init, frame)
                })
            }
            Expression::Unary {
                op: UnaryOperator::Negate,
                expr,
            } => Value::Float(sub!(*expr).as_floats().iter().map(|v| -v).collect()),
            Expression::Binary { op, left, right } => {
                let left = sub!(*left);
                let right = sub!(*right);
                binary(*op, &left, &right)
            }
            Expression::Select {
                condition,
                accept,
                reject,
            } => match sub!(*condition) {
                Value::Bool(true) => sub!(*accept),
                Value::Bool(false) => sub!(*reject),
                other => panic!("select on {other:?} is unsupported"),
            },
            applied @ (Expression::Math { .. } | Expression::As { .. }) => {
                self.eval_applied(arena, applied, frame)
            }
            other => panic!("expression {other:?} is unsupported"),
        }
    }
}

fn lanes(size: VectorSize) -> usize {
    match size {
        VectorSize::Bi => 2,
        VectorSize::Tri => 3,
        VectorSize::Quad => 4,
    }
}

/// Apply `f` to matching lanes, one operand broadcasting when it is a scalar.
fn zip(a: &[f32], b: &[f32], f: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let n = a.len().max(b.len());
    (0..n).map(|i| f(a[i % a.len()], b[i % b.len()])).collect()
}

fn binary(op: BinaryOperator, left: &Value, right: &Value) -> Value {
    if let (Value::Uint(a), Value::Uint(b)) = (left, right) {
        return match op {
            BinaryOperator::Equal => Value::Bool(a == b),
            BinaryOperator::NotEqual => Value::Bool(a != b),
            other => panic!("u32 operator {other:?} is unsupported"),
        };
    }
    let (a, b) = (left.as_floats(), right.as_floats());
    let compare = |f: fn(f32, f32) -> bool| Value::Bool(f(a[0], b[0]));
    match op {
        BinaryOperator::Add => Value::Float(zip(a, b, |x, y| x + y)),
        BinaryOperator::Subtract => Value::Float(zip(a, b, |x, y| x - y)),
        BinaryOperator::Multiply => Value::Float(zip(a, b, |x, y| x * y)),
        BinaryOperator::Divide => Value::Float(zip(a, b, |x, y| x / y)),
        BinaryOperator::Less => compare(|x, y| x < y),
        BinaryOperator::LessEqual => compare(|x, y| x <= y),
        BinaryOperator::Greater => compare(|x, y| x > y),
        BinaryOperator::GreaterEqual => compare(|x, y| x >= y),
        other => panic!("float operator {other:?} is unsupported"),
    }
}

fn math(fun: MathFunction, args: &[Value]) -> Value {
    let first = args[0].as_floats();
    let map = |f: fn(f32) -> f32| Value::Float(first.iter().map(|v| f(*v)).collect());
    match fun {
        MathFunction::Abs => map(f32::abs),
        MathFunction::Sqrt => map(f32::sqrt),
        MathFunction::Floor => map(f32::floor),
        MathFunction::Fract => map(|v| v - v.floor()),
        MathFunction::Max => Value::Float(zip(first, args[1].as_floats(), f32::max)),
        MathFunction::Min => Value::Float(zip(first, args[1].as_floats(), f32::min)),
        MathFunction::Dot => {
            let second = args[1].as_floats();
            Value::floats(&[first.iter().zip(second).map(|(a, b)| a * b).sum()])
        }
        MathFunction::Length => Value::floats(&[first.iter().map(|v| v * v).sum::<f32>().sqrt()]),
        other => panic!("math function {other:?} is unsupported"),
    }
}
