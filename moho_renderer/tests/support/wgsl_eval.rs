//! Runs a pure WGSL function on the CPU, so a test checks the maths the shader really does.
//! Covers what such functions use (float vectors, a `u32` argument, straight-line code); it
//! panics on anything else, naming it.

use naga::{BinaryOperator as Op, Expression as E, Literal, MathFunction, Statement};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    U32(u32),
    Bool(bool),
    /// A float scalar (one component) or vector.
    F32(Vec<f32>),
}

impl Value {
    pub fn floats(&self) -> &[f32] {
        match self {
            Self::F32(v) => v,
            other => panic!("expected floats, got {other:?}"),
        }
    }
}

/// The value `name` in `module` returns for `arguments`.
pub fn call(module: &naga::Module, name: &str, arguments: &[Value]) -> Value {
    let (_, function) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the shader has no function {name}"));
    for statement in &function.body {
        match statement {
            // Expressions are evaluated where they are used.
            Statement::Emit(_) => {}
            Statement::Return { value: Some(value) } => {
                return eval(module, &function.expressions, arguments, *value);
            }
            other => panic!("{name}: unsupported statement {other:?}"),
        }
    }
    panic!("{name} returns nothing")
}

fn eval(
    module: &naga::Module,
    expressions: &naga::Arena<E>,
    arguments: &[Value],
    handle: naga::Handle<E>,
) -> Value {
    let eval = |h| eval(module, expressions, arguments, h);
    match &expressions[handle] {
        E::Literal(Literal::F32(v)) => Value::F32(vec![*v]),
        E::Literal(Literal::U32(v)) => Value::U32(*v),
        E::Constant(constant) => {
            let init = module.constants[*constant].init;
            self::eval(module, &module.global_expressions, &[], init)
        }
        E::ZeroValue(ty) => match module.types[*ty].inner {
            naga::TypeInner::Vector { size, .. } => Value::F32(vec![0.0; size as usize]),
            ref other => panic!("unsupported zero value {other:?}"),
        },
        E::FunctionArgument(index) => arguments[*index as usize].clone(),
        E::Splat { size, value } => Value::F32(vec![eval(*value).floats()[0]; *size as usize]),
        E::Compose { components, .. } => Value::F32(
            components
                .iter()
                .flat_map(|c| eval(*c).floats().to_vec())
                .collect(),
        ),
        E::AccessIndex { base, index } => Value::F32(vec![eval(*base).floats()[*index as usize]]),
        E::Unary {
            op: naga::UnaryOperator::Negate,
            expr,
        } => Value::F32(eval(*expr).floats().iter().map(|v| -v).collect()),
        E::Binary {
            op: Op::Equal,
            left,
            right,
        } => Value::Bool(eval(*left) == eval(*right)),
        E::Binary { op, left, right } => binary(*op, eval(*left).floats(), eval(*right).floats()),
        E::Select {
            condition,
            accept,
            reject,
        } => match eval(*condition) {
            Value::Bool(true) => eval(*accept),
            Value::Bool(false) => eval(*reject),
            other => panic!("unsupported select condition {other:?}"),
        },
        E::Math {
            fun: MathFunction::Abs,
            arg,
            ..
        } => Value::F32(eval(*arg).floats().iter().map(|v| v.abs()).collect()),
        E::Math {
            fun: MathFunction::Max,
            arg,
            arg1: Some(other),
            ..
        } => zip(eval(*arg).floats(), eval(*other).floats(), f32::max),
        other => panic!("unsupported expression {other:?}"),
    }
}

fn binary(op: Op, left: &[f32], right: &[f32]) -> Value {
    zip(left, right, |a, b| match op {
        Op::Add => a + b,
        Op::Subtract => a - b,
        Op::Multiply => a * b,
        Op::Divide => a / b,
        other => panic!("unsupported operator {other:?}"),
    })
}

/// `f` on each pair of components; a scalar side is used for every component of the other.
fn zip(left: &[f32], right: &[f32], f: impl Fn(f32, f32) -> f32) -> Value {
    let at = |side: &[f32], i: usize| if side.len() == 1 { side[0] } else { side[i] };
    Value::F32(
        (0..left.len().max(right.len()))
            .map(|i| f(at(left, i), at(right, i)))
            .collect(),
    )
}
