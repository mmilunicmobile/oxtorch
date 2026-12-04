use std::collections::HashMap;

use string_interner::DefaultStringInterner;

use crate::{
    errors::CompilerError,
    lexer::Symbol,
    pretyper::Operation,
    typer::{
        ExprType, FunctionType, PolyType, ScalarType, TypedAnnotatedExpr, TypedDefinition,
        TypedExpression, dimensions_match,
    },
};

/// Built-ins share a type signature with the checker and map directly to Python.
pub struct BuiltinFunction {
    pub name: &'static str,
    pub target: &'static str,
    pub signature: FunctionType,
}

pub fn builtins() -> Vec<BuiltinFunction> {
    Vec::new()
}

pub fn builtin_signatures(
    builtins: &[BuiltinFunction],
    interner: &mut DefaultStringInterner,
) -> HashMap<Symbol, FunctionType> {
    builtins
        .iter()
        .map(|builtin| {
            (
                interner.get_or_intern(builtin.name),
                builtin.signature.clone(),
            )
        })
        .collect()
}

/// Generate ordinary PyTorch source. Types are used only at compile time;
/// the output contains no validation, shape solver, or broadcasting wrappers.
pub fn transpile_to_torch(
    definitions: &[TypedDefinition],
    interner: &DefaultStringInterner,
    builtins: &[BuiltinFunction],
) -> Result<String, CompilerError> {
    let mut generator = Generator {
        interner,
        targets: builtins
            .iter()
            .map(|builtin| (builtin.name, builtin.target))
            .collect(),
        dimensions: Vec::new(),
        code: "import torch\n".into(),
    };
    for definition in definitions {
        generator.definition(definition)?;
    }
    Ok(generator.code)
}

struct Generator<'a> {
    interner: &'a DefaultStringInterner,
    targets: HashMap<&'a str, &'a str>,
    dimensions: Vec<(PolyType, String)>,
    code: String,
}

type Output = Result<String, CompilerError>;

impl Generator<'_> {
    fn name(&self, symbol: Symbol) -> String {
        python_name(self.interner.resolve(symbol).expect("interned symbol"))
    }

    fn target(&self, symbol: Symbol) -> String {
        let name = self.interner.resolve(symbol).expect("interned symbol");
        self.targets
            .get(name)
            .map(|target| (*target).to_owned())
            .unwrap_or_else(|| self.name(symbol))
    }

    fn line(&mut self, line: &str) {
        self.code.push_str("    ");
        self.code.push_str(line);
        self.code.push('\n');
    }

    fn definition(&mut self, definition: &TypedDefinition) -> Result<(), CompilerError> {
        self.dimensions.clear();
        let mut parameters = Vec::new();
        let mut signature = Vec::new();
        for parameter in &definition.input {
            let name = self.name(parameter.v.0);
            self.bind_shape(&parameter.v.1, &name);
            parameters.push(name);
            signature.push(format!(
                "{}: {}",
                self.interner.resolve(parameter.v.0).unwrap(),
                type_comment(&parameter.v.1)
            ));
        }
        self.code.push_str(&format!(
            "\n\ndef {}({}):\n",
            self.name(definition.name.v),
            parameters.join(", ")
        ));
        self.line(&format!(
            "\"\"\"{}({}): {}\"\"\"",
            self.interner.resolve(definition.name.v).unwrap(),
            signature.join(", "),
            type_comment(&definition.output.v)
        ));
        self.statement(&definition.body, true)
    }

    fn bind_shape(&mut self, ty: &ExprType, value: &str) {
        if ty.scalar == ScalarType::Unit {
            return;
        }
        for (axis, dimension) in ty.shape.iter().enumerate() {
            if !self
                .dimensions
                .iter()
                .any(|(known, _)| dimensions_match(known, dimension))
            {
                self.dimensions.push((
                    dimension.clone(),
                    format!("{value}.shape[{}]", axis as isize - ty.shape.len() as isize),
                ));
            }
        }
    }

    fn dimension(&self, dimension: &PolyType, pos: (usize, usize)) -> Output {
        if let Some((_, value)) = self
            .dimensions
            .iter()
            .find(|(known, _)| dimensions_match(known, dimension))
        {
            return Ok(value.clone());
        }
        let mut terms = Vec::new();
        for (factors, coefficient) in &dimension.terms {
            if *coefficient == 0 {
                continue;
            }
            let mut term = Vec::new();
            if *coefficient != 1 || factors.is_empty() {
                term.push(coefficient.to_string());
            }
            for (symbol, power) in factors {
                if *power == 0 {
                    continue;
                }
                let value = self.dimensions.iter().find(|(known, _)| dimensions_match(known, &PolyType::mon(symbol.clone()))).map(|(_, value)| value.clone()).ok_or_else(|| CompilerError::PositionError(format!("cannot erase dimension `{symbol}`: no tensor axis supplies its extent"), pos))?;
                term.push(if *power == 1 {
                    value
                } else {
                    format!("({value} ** {power})")
                });
            }
            terms.push(term.join(" * "));
        }
        Ok(if terms.is_empty() {
            "0".into()
        } else {
            terms.join(" + ")
        })
    }

    /// Emit sequencing and assignments as statements wherever possible.
    fn statement(&mut self, node: &TypedAnnotatedExpr, tail: bool) -> Result<(), CompilerError> {
        match &node.expr {
            TypedExpression::InternalCall(ops, args)
                if matches!(ops.as_slice(), [Operation::Semicolon]) =>
            {
                self.statement(&args[0], false)?;
                self.statement(&args[1], tail)
            }
            TypedExpression::InternalCall(ops, args)
                if matches!(ops.as_slice(), [Operation::Assign]) =>
            {
                let name = self.name(assignment_target(&args[0]));
                let value = self.expression(&args[1])?;
                self.line(&format!("{name} = {value}"));
                self.bind_shape(value_type(&args[1]), &name);
                if tail {
                    self.line("return None");
                }
                Ok(())
            }
            _ => {
                let value = self.expression(node)?;
                if tail {
                    self.line(&format!("return {value}"));
                } else if value != "None" {
                    self.line(&value);
                }
                Ok(())
            }
        }
    }

    fn expression(&mut self, node: &TypedAnnotatedExpr) -> Output {
        use TypedExpression::*;
        Ok(match &node.expr {
            New(_) => "None".into(),
            Literal(literal) => match literal {
                crate::lexer::Literal::Boolean(value) => {
                    if *value {
                        "True".into()
                    } else {
                        "False".into()
                    }
                }
                crate::lexer::Literal::Integer(value) => value.to_string(),
                crate::lexer::Literal::Float(value) if value.is_infinite() => format!(
                    "float('{}inf')",
                    if value.is_sign_negative() { "-" } else { "" }
                ),
                crate::lexer::Literal::Float(value) => format!("{value:?}"),
            },
            Variable(symbol) => {
                if matches!(&node.ty, Ok(Some((_, true)))) {
                    self.name(*symbol)
                } else {
                    "None".into()
                }
            }
            Colon(value, annotation) => {
                let expression = self.expression(value)?;
                if matches!(&node.ty, Ok(Some((_, true)))) {
                    self.bind_shape(&annotation.v, &format!("({expression})"));
                }
                expression
            }
            Call(name, args) => {
                let args = args
                    .iter()
                    .map(|arg| self.expression(arg))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("{}({})", self.target(name.v), args.join(", "))
            }
            IndexExpression(value, indices) => {
                let expression = self.expression(value)?;
                if value_type(value).scalar == ScalarType::Unit {
                    "None".into()
                } else if indices.is_empty() {
                    expression
                } else {
                    format!(
                        "{expression}[..., {}]",
                        indices
                            .iter()
                            .map(|index| self.name(index.v))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            InternalCall(ops, args) => {
                let values = args
                    .iter()
                    .map(|arg| self.expression(arg))
                    .collect::<Result<Vec<_>, _>>()?;
                match ops[0] {
                    Operation::Assign => format!(
                        "(({} := {}), None)[1]",
                        self.name(assignment_target(&args[0])),
                        values[1]
                    ),
                    Operation::Semicolon => format!("({}, {})[1]", values[0], values[1]),
                    ref operation => {
                        operation_expression(operation, &values, tensor_expression(&args[0]))
                    }
                }
            }
            ComprehensionExpression(prefix, body, output) => {
                let mut extents = HashMap::new();
                self.collect_indices(body, &mut extents)?;
                let mut order = output.iter().map(|index| index.v).collect::<Vec<_>>();
                let mut omitted = extents
                    .keys()
                    .filter(|symbol| !order.contains(symbol))
                    .copied()
                    .collect::<Vec<_>>();
                omitted.sort_by_key(|symbol| self.interner.resolve(*symbol).unwrap());
                order.extend(omitted);
                let mut expression = self.expression(body)?;
                if order.is_empty() {
                    return Ok(expression);
                }
                if value_type(body).scalar == ScalarType::Unit && prefix.is_none() {
                    for symbol in order.iter().rev() {
                        expression = format!(
                            "[{expression} for {} in range({})]",
                            self.name(*symbol),
                            extents[symbol]
                        );
                    }
                    return Ok(format!("({expression}, None)[1]"));
                }
                if !tensor_expression(body) {
                    expression = format!("torch.as_tensor({expression})");
                }
                let mut rank = 0;
                for (axis, symbol) in order.iter().enumerate().rev() {
                    rank += 1;
                    expression = format!(
                        "torch.stack([{expression} for {} in range({})], dim=-{rank})",
                        self.name(*symbol),
                        extents[symbol]
                    );
                    if axis >= output.len() {
                        if let Some(prefix) = prefix {
                            let Variable(symbol) = prefix.expr else {
                                unreachable!()
                            };
                            expression = format!("{}({expression})", self.target(symbol));
                            rank -= 1;
                        }
                    }
                }
                expression
            }
        })
    }

    fn collect_indices(
        &mut self,
        node: &TypedAnnotatedExpr,
        extents: &mut HashMap<Symbol, String>,
    ) -> Result<(), CompilerError> {
        match &node.expr {
            TypedExpression::IndexExpression(value, indices) => {
                let ty = value_type(value);
                for (axis, index) in indices.iter().enumerate() {
                    let extent = self
                        .dimension(&ty.shape[axis], index.pos)
                        .or_else(|error| {
                            if ty.scalar == ScalarType::Unit {
                                Err(error)
                            } else {
                                Ok(format!(
                                    "({}).shape[{}]",
                                    self.expression(value)?,
                                    axis as isize - ty.shape.len() as isize
                                ))
                            }
                        })?;
                    extents.entry(index.v).or_insert(extent);
                }
                self.collect_indices(value, extents)?;
            }
            TypedExpression::Colon(value, annotation) => {
                self.collect_indices(value, extents)?;
                if let Ok(Some((actual, true))) = &value.ty {
                    for (expected, actual) in annotation.v.shape.iter().zip(&actual.shape) {
                        if let Ok(extent) = self.dimension(actual, node.pos) {
                            self.dimensions.push((expected.clone(), extent));
                        }
                    }
                }
            }
            TypedExpression::Call(_, args) | TypedExpression::InternalCall(_, args) => {
                for arg in args {
                    self.collect_indices(arg, extents)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
}

fn value_type(node: &TypedAnnotatedExpr) -> &ExprType {
    &node
        .ty
        .as_ref()
        .expect("checked expression")
        .as_ref()
        .expect("typed value")
        .0
}

fn assignment_target(node: &TypedAnnotatedExpr) -> Symbol {
    match &node.expr {
        TypedExpression::Variable(symbol) => *symbol,
        TypedExpression::Colon(value, _) => assignment_target(value),
        _ => unreachable!("checked assignment target"),
    }
}

fn tensor_expression(node: &TypedAnnotatedExpr) -> bool {
    match &node.expr {
        TypedExpression::Variable(_) | TypedExpression::IndexExpression(..) => {
            value_type(node).scalar != ScalarType::Unit
        }
        TypedExpression::Colon(value, _) => tensor_expression(value),
        TypedExpression::ComprehensionExpression(..) => true,
        TypedExpression::InternalCall(ops, args)
            if !matches!(ops.as_slice(), [Operation::Assign]) =>
        {
            if matches!(ops.as_slice(), [Operation::Semicolon]) {
                tensor_expression(&args[1])
            } else {
                args.iter().any(tensor_expression)
            }
        }
        _ => false,
    }
}

fn operation_expression(operation: &Operation, values: &[String], tensor: bool) -> String {
    use Operation::*;
    let a = &values[0];
    match operation {
        UnaryPlus => format!("(+{a})"),
        UnaryMinus => format!("(-{a})"),
        UnaryBang if tensor => format!("torch.logical_not({a})"),
        UnaryBang => format!("(not {a})"),
        _ => {
            let op = match operation {
                Plus => "+",
                Minus => "-",
                Times => "*",
                Div => "/",
                At => "@",
                Eq => "==",
                Neq => "!=",
                Leq => "<=",
                Lt => "<",
                Geq => ">=",
                Gt => ">",
                And => "&",
                Or => "|",
                _ => unreachable!(),
            };
            format!("({a} {op} {})", values[1])
        }
    }
}

fn type_comment(ty: &ExprType) -> String {
    let scalar = match ty.scalar {
        ScalarType::Float => "float",
        ScalarType::Long => "int",
        ScalarType::Boolean => "bool",
        ScalarType::Unit => "unit",
    };
    let shape = ty
        .shape
        .iter()
        .map(|poly| {
            let terms = poly
                .terms
                .iter()
                .filter(|(_, coefficient)| **coefficient != 0)
                .map(|(factors, coefficient)| {
                    let mut parts = Vec::new();
                    if *coefficient != 1 || factors.is_empty() {
                        parts.push(coefficient.to_string());
                    }
                    parts.extend(factors.iter().filter(|(_, power)| **power != 0).map(
                        |(symbol, power)| {
                            if *power == 1 {
                                symbol.clone()
                            } else {
                                format!("{symbol}^{power}")
                            }
                        },
                    ));
                    parts.join("*")
                })
                .collect::<Vec<_>>();
            if terms.is_empty() {
                "0".into()
            } else {
                terms.join(" + ")
            }
        })
        .collect::<Vec<_>>();
    format!("{scalar}({})", shape.join(","))
}

fn python_name(name: &str) -> String {
    let reserved = [
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "try", "while", "with", "yield", "torch", "range", "float",
    ];
    if !name.starts_with("_ox_") && !reserved.contains(&name) {
        name.into()
    } else {
        format!(
            "_ox_name_{}",
            name.as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::Lexer, parser, pretyper, typer};
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    fn compile(source: &str, builtins: &[BuiltinFunction]) -> String {
        let mut interner = DefaultStringInterner::new();
        let (mut lexer, errors) = Lexer::new(source, |name| interner.get_or_intern(name));
        assert!(errors.is_empty(), "{errors:?}");
        let definitions = parser::expr(&mut lexer)
            .unwrap()
            .into_iter()
            .map(|pair| pretyper::definition(pair, &interner).unwrap())
            .collect();
        let functions = builtin_signatures(builtins, &mut interner);
        let checked = typer::definitions_with_functions(definitions, &interner, functions);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        transpile_to_torch(&checked.definitions, &interner, builtins).unwrap()
    }

    fn python(source: &str) {
        let mut child = Command::new("python3")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(source.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{source}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn emits_plain_pytorch_without_a_runtime() {
        assert_eq!(
            compile(
                "def mm(a: float(N,M), b: float(M,K)): float(N,K) as (a@b)",
                &[]
            ),
            "import torch\n\n\ndef mm(a, b):\n    \"\"\"mm(a: float(N,M), b: float(M,K)): float(N,K)\"\"\"\n    return (a @ b)\n"
        );
        assert_eq!(
            compile("def f(a: float(N)): float(M) as (b = a: float(M); b)", &[]),
            "import torch\n\n\ndef f(a):\n    \"\"\"f(a: float(N)): float(M)\"\"\"\n    b = a\n    return b\n"
        );
        let source = compile(include_str!("../example/transpile.ot"), &[]);
        assert!(!source.contains("_ox_"));
        assert!(!source.contains("vmap"));
        assert!(!source.contains("raise "));
        assert!(!source.contains("if "));
        assert!(!source.contains("assert "));
        assert!(source.contains("domain = None"));
        assert!(source.contains("for j in range(a.shape[-1])"));
        assert!(source.contains("for i in range(a.shape[-2])"));
        python(&format!("import ast\nast.parse({source:?})"));
    }

    #[test]
    fn executes_direct_tensor_operations_and_comprehensions() {
        if !Command::new("python3")
            .args(["-c", "import torch"])
            .output()
            .is_ok_and(|result| result.status.success())
        {
            eprintln!("skipping PyTorch execution test: python3 has no torch");
            return;
        }
        let builtins = [
            BuiltinFunction {
                name: "sin",
                target: "torch.sin",
                signature: FunctionType {
                    input: vec![ExprType::new(ScalarType::Float, vec![])],
                    output: ExprType::new(ScalarType::Float, vec![]),
                },
            },
            BuiltinFunction {
                name: "sum",
                target: "torch.sum",
                signature: FunctionType {
                    input: vec![ExprType::new(
                        ScalarType::Float,
                        vec![PolyType::mon("N".into())],
                    )],
                    output: ExprType::new(ScalarType::Float, vec![]),
                },
            },
        ];
        let source = compile(
            r#"
            def add(a: float(), b: float()): float() as (a+b)
            def batch(a: float(B,C), b: float(C)): float(B,C) as (add(a,b))
            def mm(a: float(N,M), b: float(M,K)): float(N,K) as (a@b)
            def transpose(a: float(N,M)): float(M,N) as ({a[i,j] -> [j,i]})
            def contract(a: float(N,M), b: float(M,K)): float(N,K) as (sum{a[i,j]*b[j,k] -> [i,k]})
            def total(a: float(N,M)): float() as (sum{a[i,j]})
            def units(a: float(N)): unit(N) as ({new(N)[i]})
            def axes(a: float(I,J,K)): float(K,I,J) as ({a[i,j,k] -> [k]})
            def diagonal(a: float(N,N)): float(N) as ({a[i,i]})
            def ones(a: float(N)): float(N) as (domain = new(N); {domain[i]; 1.0 -> [i]})
            def ordered(): int() as (a=1; a + (a=2; a))
            def sine(a: float(N)): float(N) as (sin(a))
            def declare(): int() as (a; a: int(); a=3; a)
            def alias(a: float(N)): float(M) as ({b=a: float(M); b[i]})
            def logic(a: bool(N), b: bool(N)): bool(N) as (!(a&&b)||a==b)
            def forward(a: float(N)): float(N) as (later(a))
            def later(a: float(N)): float(N) as (a+1.0)
        "#,
            &builtins,
        );
        assert!(source.contains("return torch.sin(a)"));
        python(&format!(
            r#"{source}
x = torch.arange(6.0).reshape(2,3).requires_grad_()
y = torch.arange(12.0).reshape(3,4)
torch.testing.assert_close(mm(x,y), x@y)
torch.testing.assert_close(contract(x,y), x@y)
torch.testing.assert_close(total(x), x.sum())
assert units(x[0]) is None
torch.testing.assert_close(mm(x, y.expand(5,3,4)), x@y.expand(5,3,4))
torch.testing.assert_close(batch(x, torch.ones(3)), x+1)
torch.testing.assert_close(transpose(x), x.T)
xb = torch.arange(30.0).reshape(5,2,3)
torch.testing.assert_close(transpose(xb), xb.transpose(-2,-1))
z = transpose(x)
z.sum().backward()
torch.testing.assert_close(x.grad, torch.ones_like(x))
torch.testing.assert_close(axes(torch.arange(24.0).reshape(2,3,4)), torch.arange(24.0).reshape(2,3,4).permute(2,0,1))
torch.testing.assert_close(diagonal(torch.eye(3)), torch.ones(3))
torch.testing.assert_close(ones(torch.empty(3)), torch.ones(3))
assert ordered() == 3 and declare() == 3
torch.testing.assert_close(alias(torch.arange(3.0)), torch.arange(3.0))
torch.testing.assert_close(sine(x), x.sin())
a,b = torch.tensor([True,False]), torch.tensor([False,False])
torch.testing.assert_close(logic(a,b), ~(a&b)|(a==b))
torch.testing.assert_close(forward(torch.ones(3)), torch.full((3,),2.0))
# No compiler-generated empty-axis handling: this is PyTorch's own error.
try:
    transpose(torch.empty(0,3))
except RuntimeError as error:
    assert 'non-empty TensorList' in str(error)
else:
    raise AssertionError('expected the native torch.stack error')
"#
        ));
    }
}
