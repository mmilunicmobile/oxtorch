use string_interner::DefaultStringInterner;

use crate::{
    errors::CompilerError,
    lexer::{Literal, OpToken, Symbol},
    parser::{AnnotatedExpr, Expr},
    typer::{ExprType, PolyType, ScalarType},
};

#[derive(Debug, PartialEq)]
pub struct Pos<T> {
    pub v: T,
    pub pos: (usize, usize),
}

#[derive(Debug, PartialEq)]
pub struct Definition {
    pub input: Vec<Pos<(Symbol, ExprType)>>,
    pub output: Pos<ExprType>,
    pub name: Pos<Symbol>,
    pub body: Pos<Expression>,
}

#[derive(Debug, PartialEq)]
pub enum Expression {
    New(Vec<Pos<PolyType>>),
    Literal(Literal),
    Variable(Symbol),
    IndexExpression(Box<Pos<Expression>>, Vec<Pos<Symbol>>),
    ComprehensionExpression(
        Option<Box<Pos<Expression>>>,
        Box<Pos<Expression>>,
        Vec<Pos<Symbol>>,
    ),
    InternalCall(Vec<Operation>, Vec<Pos<Expression>>),
    Call(Pos<Symbol>, Vec<Pos<Expression>>),
    Colon(Box<Pos<Expression>>, Pos<ExprType>),
}

#[derive(Debug, PartialEq)]
pub enum Operation {
    Plus,
    UnaryPlus,
    Minus,
    UnaryMinus,
    Times,
    Div,
    At,
    Eq,
    Neq,
    Leq,
    Lt,
    Geq,
    Gt,
    UnaryBang,
    And,
    Or,
    Assign,
    Semicolon,
}

/// Lower one parser definition without resolving names or checking value types.
/// The interner supplies spellings for scalar types and polynomial variables.
pub fn definition(
    (signature, body): (AnnotatedExpr, AnnotatedExpr),
    interner: &DefaultStringInterner,
) -> Result<Definition, Vec<CompilerError>> {
    let mut lowerer = Lowerer {
        interner,
        errors: Vec::new(),
    };
    let signature = lowerer.signature(signature);
    let body = lowerer.expression(body);
    match (signature, body) {
        (Some((name, input, output)), Some(body)) if lowerer.errors.is_empty() => Ok(Definition {
            input,
            output,
            name,
            body,
        }),
        _ => Err(lowerer.errors),
    }
}

type Signature = (Pos<Symbol>, Vec<Pos<(Symbol, ExprType)>>, Pos<ExprType>);

struct Lowerer<'a> {
    interner: &'a DefaultStringInterner,
    errors: Vec<CompilerError>,
}

impl Lowerer<'_> {
    fn error<T>(&mut self, message: &str, pos: (usize, usize)) -> Option<T> {
        self.errors
            .push(CompilerError::PositionError(message.to_owned(), pos));
        None
    }

    fn symbol(&mut self, expr: AnnotatedExpr) -> Option<Pos<Symbol>> {
        match expr.expr {
            Expr::Identifier(v) => Some(Pos { v, pos: expr.pos }),
            _ => self.error("expected a plain identifier here", expr.pos),
        }
    }

    fn signature(&mut self, signature: AnnotatedExpr) -> Option<Signature> {
        let Expr::BinOp(OpToken::Colon, call, output) = signature.expr else {
            return self.error(
                "expected a definition signature with an explicit return type",
                signature.pos,
            );
        };
        let output = self.expr_type(*output);
        let Expr::Call(name, parameters) = call.expr else {
            return self.error(
                "expected a definition name followed by parentheses",
                call.pos,
            );
        };
        let name = self.symbol(*name);
        let input = parameters
            .into_iter()
            .filter_map(|parameter| {
                let Expr::BinOp(OpToken::Colon, name, ty) = parameter.expr else {
                    return self.error(
                        "expected a parameter name followed by `:` and a type",
                        parameter.pos,
                    );
                };
                let name = self.symbol(*name);
                let ty = self.expr_type(*ty);
                Some(Pos {
                    v: (name?.v, ty?.v),
                    pos: parameter.pos,
                })
            })
            .collect();
        Some((name?, input, output?))
    }

    fn expr_type(&mut self, ty: AnnotatedExpr) -> Option<Pos<ExprType>> {
        let Expr::Call(name, dimensions) = ty.expr else {
            return self.error("expected a scalar type followed by parentheses", ty.pos);
        };
        let scalar = match name.expr {
            Expr::Identifier(symbol) => match self.interner.resolve(symbol) {
                Some("float") => Some(ScalarType::Float),
                Some("int") => Some(ScalarType::Long),
                Some("bool") => Some(ScalarType::Boolean),
                Some("unit") => Some(ScalarType::Unit),
                _ => self.error(
                    "expected scalar type `float`, `int`, `bool`, or `unit`",
                    name.pos,
                ),
            },
            _ => self.error("expected a scalar type name", name.pos),
        };
        let shape = dimensions
            .into_iter()
            .filter_map(|dimension| self.polynomial(dimension))
            .collect();
        Some(Pos {
            v: ExprType::new(scalar?, shape),
            pos: ty.pos,
        })
    }

    fn polynomial(&mut self, expr: AnnotatedExpr) -> Option<PolyType> {
        match expr.expr {
            Expr::Identifier(symbol) => match self.interner.resolve(symbol) {
                Some(name) => Some(PolyType::mon(name.to_owned())),
                None => self.error(
                    "shape identifier is missing from the string interner",
                    expr.pos,
                ),
            },
            Expr::Literal(Literal::Integer(n)) => Some(PolyType::constant(n)),
            Expr::PreOp(op @ (OpToken::Plus | OpToken::Minus), operand) => {
                let operand = self.polynomial(*operand)?;
                Some(if op == OpToken::Minus {
                    &operand * -1
                } else {
                    operand
                })
            }
            Expr::BinOp(op @ (OpToken::Plus | OpToken::Minus | OpToken::Times), left, right) => {
                let left = self.polynomial(*left);
                let right = self.polynomial(*right);
                let (left, right) = (left?, right?);
                Some(match op {
                    OpToken::Plus => &left + &right,
                    OpToken::Minus => &left + &(&right * -1),
                    OpToken::Times => &left * &right,
                    _ => unreachable!(),
                })
            }
            _ => self.error(
                "expected a shape polynomial using identifiers, integers, `+`, `-`, or `*`",
                expr.pos,
            ),
        }
    }

    fn expression(&mut self, expr: AnnotatedExpr) -> Option<Pos<Expression>> {
        let v = match expr.expr {
            Expr::New(dimensions) => Expression::New(
                dimensions
                    .into_iter()
                    .filter_map(|dimension| {
                        let pos = dimension.pos;
                        self.polynomial(dimension).map(|v| Pos { v, pos })
                    })
                    .collect(),
            ),
            Expr::Literal(value) => Expression::Literal(value),
            Expr::Identifier(symbol) => Expression::Variable(symbol),
            Expr::Call(name, arguments) => {
                let name = self.symbol(*name);
                let arguments = arguments
                    .into_iter()
                    .filter_map(|arg| self.expression(arg))
                    .collect();
                Expression::Call(name?, arguments)
            }
            Expr::IndexOp(value, indices) => {
                let value = self.expression(*value);
                let indices = indices
                    .into_iter()
                    .filter_map(|index| self.symbol(index))
                    .collect();
                Expression::IndexExpression(Box::new(value?), indices)
            }
            Expr::Comprehension(prefix, body, indices) => {
                let prefix = match prefix {
                    Some(prefix) => Some(self.expression(*prefix).map(Box::new)),
                    None => None,
                };
                let body = self.expression(*body);
                let indices = indices
                    .into_iter()
                    .filter_map(|index| self.symbol(index))
                    .collect();
                let prefix = match prefix {
                    Some(prefix) => Some(prefix?),
                    None => None,
                };
                Expression::ComprehensionExpression(prefix, Box::new(body?), indices)
            }
            Expr::BinOp(OpToken::Colon, value, ty) => {
                let value = self.expression(*value);
                let ty = self.expr_type(*ty);
                Expression::Colon(Box::new(value?), ty?)
            }
            Expr::BinOp(op, left, right) => {
                let operation = match op {
                    OpToken::Plus => Operation::Plus,
                    OpToken::Minus => Operation::Minus,
                    OpToken::Times => Operation::Times,
                    OpToken::Div => Operation::Div,
                    OpToken::At => Operation::At,
                    OpToken::Eq => Operation::Eq,
                    OpToken::Neq => Operation::Neq,
                    OpToken::Leq => Operation::Leq,
                    OpToken::Lt => Operation::Lt,
                    OpToken::Geq => Operation::Geq,
                    OpToken::Gt => Operation::Gt,
                    OpToken::And => Operation::And,
                    OpToken::Or => Operation::Or,
                    OpToken::Assign => Operation::Assign,
                    OpToken::Semicolon => Operation::Semicolon,
                    _ => return self.error("unsupported binary operator", expr.pos),
                };
                let left = self.expression(*left);
                let right = self.expression(*right);
                Expression::InternalCall(vec![operation], vec![left?, right?])
            }
            Expr::PreOp(op, operand) => {
                let operation = match op {
                    OpToken::Plus => Operation::UnaryPlus,
                    OpToken::Minus => Operation::UnaryMinus,
                    OpToken::Bang => Operation::UnaryBang,
                    _ => return self.error("unsupported prefix operator", expr.pos),
                };
                Expression::InternalCall(vec![operation], vec![self.expression(*operand)?])
            }
            Expr::PostOp(_, _) => return self.error("unsupported postfix operator", expr.pos),
        };
        Some(Pos { v, pos: expr.pos })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::Lexer, parser};

    fn parse(source: &str, interner: &mut DefaultStringInterner) -> (AnnotatedExpr, AnnotatedExpr) {
        let (mut lexer, errors) = Lexer::new(source, |name| interner.get_or_intern(name));
        assert!(errors.is_empty(), "{errors:?}");
        parser::expr(&mut lexer).unwrap().remove(0)
    }

    fn lower(source: &str) -> Result<Definition, Vec<CompilerError>> {
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let parsed = parse(source, &mut interner);
        definition(parsed, &interner)
    }

    #[test]
    fn lowers_signature_polynomials_and_source_positions() {
        let source =
            "def f(a: float(N * (M + 2) - -3), b: int(), c: bool(), d: unit()): float(+N) as (a)";
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let (signature, body) = parse(source, &mut interner);
        let body_pos = body.pos;
        let result = definition((signature, body), &interner).unwrap();
        assert_eq!(
            result.name,
            Pos {
                v: interner.get("f").unwrap(),
                pos: (4, 5)
            }
        );
        let n = PolyType::mon("N".to_owned());
        let m = PolyType::mon("M".to_owned());
        let shape = &(&n * &(&m + 2)) + 3;
        assert_eq!(
            result.input[0].v.1,
            ExprType::new(ScalarType::Float, vec![shape])
        );
        for (input, scalar) in
            result.input[1..]
                .iter()
                .zip([ScalarType::Long, ScalarType::Boolean, ScalarType::Unit])
        {
            assert_eq!(input.v.1, ExprType::new(scalar, vec![]));
        }
        assert_eq!(result.output.v, ExprType::new(ScalarType::Float, vec![n]));
        assert_eq!(result.body.pos, body_pos);
        assert_eq!(
            result.body.v,
            Expression::Variable(interner.get("a").unwrap())
        );
        assert_eq!(lower("def f(): unit() as (new())").unwrap().input.len(), 0);
    }

    #[test]
    fn lowers_new_dimensions_as_polynomials_with_positions() {
        let source = "def f(a: float(N,M)): unit(N,N*M+2) as (new(N, N * M + 2))";
        let result = lower(source).unwrap();
        let Expression::New(dimensions) = result.body.v else {
            panic!()
        };
        assert_eq!(dimensions.len(), 2);
        let n = PolyType::mon("N".into());
        let m = PolyType::mon("M".into());
        assert_eq!(dimensions[0].v, n);
        assert_eq!(dimensions[1].v, &(&n * &m) + 2);
        assert_eq!(&source[dimensions[0].pos.0..dimensions[0].pos.1], "N");
        assert_eq!(
            &source[dimensions[1].pos.0..dimensions[1].pos.1],
            "N * M + 2"
        );
        assert_eq!(
            &source[result.body.pos.0..result.body.pos.1],
            "new(N, N * M + 2)"
        );
        assert!(
            matches!(lower("def f(): unit() as (new())").unwrap().body.v,
            Expression::New(dimensions) if dimensions.is_empty())
        );
    }

    #[test]
    fn rejects_value_expressions_in_new_dimensions() {
        for dimension in ["true", "1.5", "g()", "a[i]", "N/2", "a=1", "new()"] {
            let source = format!("def f(): unit() as (new({dimension}))");
            let errors = lower(&source).unwrap_err();
            assert_eq!(errors.len(), 1, "{source}: {errors:?}");
            let CompilerError::PositionError(message, _) = &errors[0];
            assert!(message.contains("shape polynomial"));
        }
        let errors = lower("def f(): unit() as (new(true, 1.5))").unwrap_err();
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn new_requires_parentheses_and_is_reserved() {
        for source in [
            "def f(): unit() as (new)",
            "def f(): unit() as (new(1)",
            "def new(): unit() as (new())",
        ] {
            let mut interner: DefaultStringInterner = DefaultStringInterner::new();
            let (mut lexer, errors) = Lexer::new(source, |name| interner.get_or_intern(name));
            assert!(errors.is_empty());
            // Reserved `new` cannot supply an ordinary function signature, either.
            match parser::expr(&mut lexer) {
                Err(errors) => assert!(!errors.is_empty()),
                Ok(definitions) => {
                    assert!(definition(definitions.into_iter().next().unwrap(), &interner).is_err())
                }
            }
        }
    }

    #[test]
    fn preserves_assignment_colon_precedence_and_binary_sequencing() {
        let result = lower("def f(): float() as (a = b : float(N); a : float(N) = b)").unwrap();
        let Expression::InternalCall(ops, statements) = result.body.v else {
            panic!()
        };
        assert_eq!(ops, vec![Operation::Semicolon]);
        assert_eq!(statements.len(), 2);
        for (statement, colon_index) in statements.iter().zip([1, 0]) {
            let Expression::InternalCall(ops, args) = &statement.v else {
                panic!()
            };
            assert_eq!(*ops, vec![Operation::Assign]);
            assert_eq!(args.len(), 2);
            assert!(matches!(args[colon_index].v, Expression::Colon(..)));
            assert!(matches!(args[1 - colon_index].v, Expression::Variable(_)));
        }
        let result = lower("def f(): int() as (a + b * c)").unwrap();
        let Expression::InternalCall(ops, args) = result.body.v else {
            panic!()
        };
        assert_eq!(ops, vec![Operation::Plus]);
        assert!(
            matches!(&args[1].v, Expression::InternalCall(ops, _) if *ops == vec![Operation::Times])
        );
    }

    #[test]
    fn lowers_every_value_operator_without_typechecking() {
        for (operator, expected) in [
            ("+", Operation::Plus),
            ("-", Operation::Minus),
            ("*", Operation::Times),
            ("/", Operation::Div),
            ("@", Operation::At),
            ("==", Operation::Eq),
            ("!=", Operation::Neq),
            ("<=", Operation::Leq),
            ("<", Operation::Lt),
            (">=", Operation::Geq),
            (">", Operation::Gt),
            ("&&", Operation::And),
            ("||", Operation::Or),
            ("=", Operation::Assign),
            (";", Operation::Semicolon),
        ] {
            let result = lower(&format!("def f(): int() as (a {operator} b)")).unwrap();
            let Expression::InternalCall(ops, args) = result.body.v else {
                panic!()
            };
            assert_eq!(ops, vec![expected]);
            assert_eq!(args.len(), 2);
        }
        for (operator, expected) in [
            ("+", Operation::UnaryPlus),
            ("-", Operation::UnaryMinus),
            ("!", Operation::UnaryBang),
        ] {
            let result = lower(&format!("def f(): int() as ({operator}a)")).unwrap();
            let Expression::InternalCall(ops, args) = result.body.v else {
                panic!()
            };
            assert_eq!(ops, vec![expected]);
            assert_eq!(args.len(), 1);
        }
        // Both nested comparisons and duplicate parameters are left for the typer.
        assert!(lower("def f(a: int(), a: int()): int() as (a < b < c)").is_ok());
        // Scalar names in value position remain ordinary function calls.
        assert!(matches!(
            lower("def f(): float() as (float(1))").unwrap().body.v,
            Expression::Call(..)
        ));
    }

    #[test]
    fn retains_comprehension_prefix_body_and_symbol_indices() {
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let parsed = parse(
            "def f(): float() as (sum{g(A[i,j]) -> [i,j]})",
            &mut interner,
        );
        let result = definition(parsed, &interner).unwrap();
        let Expression::ComprehensionExpression(Some(prefix), body, indices) = result.body.v else {
            panic!()
        };
        assert_eq!(prefix.v, Expression::Variable(interner.get("sum").unwrap()));
        assert_eq!(
            indices.iter().map(|index| index.v).collect::<Vec<_>>(),
            vec![interner.get("i").unwrap(), interner.get("j").unwrap()]
        );
        let Expression::Call(name, args) = body.v else {
            panic!()
        };
        assert_eq!(name.v, interner.get("g").unwrap());
        let Expression::IndexExpression(value, indices) = &args[0].v else {
            panic!()
        };
        assert_eq!(value.v, Expression::Variable(interner.get("A").unwrap()));
        assert_eq!(indices.len(), 2);
        assert!(matches!(
            lower("def f(): int() as ({1})").unwrap().body.v,
            Expression::ComprehensionExpression(None, _, _)
        ));
        // Prefixes are expressions, not restricted to plain symbols.
        assert!(lower("def f(): int() as (g(x){1 -> [i]})").is_ok());
    }

    #[test]
    fn rejects_structural_errors_and_collects_independent_diagnostics() {
        for source in [
            "def f as (1)",
            "def f() as (1)",
            "def f: int() as (1)",
            "def f(a): int() as (1)",
            "def f(1: int()): int() as (1)",
            "def f(): float as (1)",
            "def f(): integer() as (1)",
            "def f(): float(N / 2) as (1)",
            "def f(): float(true) as (1)",
            "def f(): int() as (A[i + 1])",
            "def f(): int() as ({1 -> [i + 1]})",
            "def f(): int() as (f(x)(y))",
            "def f(): int() as (a : float)",
        ] {
            assert!(!lower(source).unwrap_err().is_empty(), "{source}");
        }
        let source = "def f(a: float, b: unknown()): int() as (A[i + 1] + g(x)(y))";
        let errors = lower(source).unwrap_err();
        assert_eq!(errors.len(), 4);
        for CompilerError::PositionError(_, (start, end)) in errors {
            assert!(start < end && end <= source.len());
        }
    }

    #[test]
    fn parser_rejects_trailing_semicolons_before_lowering() {
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let (mut lexer, errors) = Lexer::new("def f(): int() as (1;)", |name| {
            interner.get_or_intern(name)
        });
        assert!(errors.is_empty());
        assert!(parser::expr(&mut lexer).is_err());
    }
}
