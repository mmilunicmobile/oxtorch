use core::fmt;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::{Add, Mul},
};

use string_interner::DefaultStringInterner;

use crate::{
    errors::CompilerError,
    lexer::{Literal, Symbol},
    pretyper::{Definition, Expression, Operation, Pos},
};

#[derive(Clone, Debug, PartialEq)]
pub struct PolyType {
    pub(crate) terms: BTreeMap<BTreeMap<String, i64>, i64>,
}

impl PolyType {
    pub fn new() -> Self {
        PolyType {
            terms: BTreeMap::new(),
        }
    }

    pub fn mon(sym: String) -> Self {
        let mut terms = BTreeMap::new();
        let mut monomial = BTreeMap::new();
        monomial.insert(sym, 1);
        terms.insert(monomial, 1);
        PolyType { terms }
    }

    pub fn constant(num: i64) -> Self {
        let mut terms = BTreeMap::new();
        let constant = BTreeMap::new();
        terms.insert(constant, num);
        PolyType { terms }
    }
}

impl Add for &PolyType {
    type Output = PolyType;

    fn add(self, rhs: Self) -> Self::Output {
        let mut out = self.clone();
        for (term, factor) in &rhs.terms {
            let factor_out = out.terms.entry(term.clone()).or_insert(0);
            *factor_out += factor;
        }
        out
    }
}

impl Mul for &PolyType {
    type Output = PolyType;

    fn mul(self, rhs: Self) -> Self::Output {
        let mut out = PolyType::new();
        for (term_self, factor_self) in &self.terms {
            for (term_other, factor_other) in &rhs.terms {
                let mut term = term_self.clone();
                for (sym, pow) in term_other {
                    let pow_self = term.entry(sym.clone()).or_insert(0);
                    *pow_self += pow;
                }

                let factor_out = out.terms.entry(term).or_insert(0);
                *factor_out += factor_self * factor_other;
            }
        }
        out
    }
}

impl Mul<i64> for &PolyType {
    type Output = PolyType;

    fn mul(self, rhs: i64) -> Self::Output {
        self * &PolyType::constant(rhs)
    }
}

impl Mul<&PolyType> for i64 {
    type Output = PolyType;

    fn mul(self, rhs: &PolyType) -> Self::Output {
        rhs * &PolyType::constant(self)
    }
}

impl Add<i64> for &PolyType {
    type Output = PolyType;

    fn add(self, rhs: i64) -> Self::Output {
        self + &PolyType::constant(rhs)
    }
}

impl Add<&PolyType> for i64 {
    type Output = PolyType;

    fn add(self, rhs: &PolyType) -> Self::Output {
        rhs + &PolyType::constant(self)
    }
}

impl fmt::Display for PolyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Use the write! macro to push the formatted string into the Formatter
        // Do not add a trailing semicolon so that the Result is returned implicitly
        let mut first_term = true;
        for (term, factor) in &self.terms {
            if !first_term {
                write!(f, " + ")?;
            } else {
                first_term = false;
            }

            write!(f, "{}", factor)?;

            for (sym, pow) in term {
                write!(f, " * {}^{}", sym, pow)?;
            }
        }
        Ok(())
    }
}

/// The state at this occurrence, before any later expressions are visited.
pub type ParsingExprType = Option<(ExprType, bool)>;
type Typing = Result<ParsingExprType, Option<CompilerError>>;
type Check<T> = Result<T, Option<CompilerError>>;

#[derive(Clone, Debug, PartialEq)]
pub struct ExprType {
    pub scalar: ScalarType,
    pub shape: Vec<PolyType>,
}

impl ExprType {
    pub(crate) fn new(scalar: ScalarType, shape: Vec<PolyType>) -> Self {
        Self { scalar, shape }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarType {
    Float,
    Long,
    Boolean,
    Unit,
}

#[derive(Debug, PartialEq)]
pub struct TypedAnnotatedExpr {
    pub expr: TypedExpression,
    pub pos: (usize, usize),
    /// `Err(None)` propagates an error already reported by a child.
    pub ty: Typing,
}

#[derive(Debug, PartialEq)]
pub enum TypedExpression {
    New(Vec<Pos<PolyType>>),
    Literal(Literal),
    Variable(Symbol),
    IndexExpression(Box<TypedAnnotatedExpr>, Vec<Pos<Symbol>>),
    ComprehensionExpression(
        Option<Box<TypedAnnotatedExpr>>,
        Box<TypedAnnotatedExpr>,
        Vec<Pos<Symbol>>,
    ),
    InternalCall(Vec<Operation>, Vec<TypedAnnotatedExpr>),
    Call(Pos<Symbol>, Vec<TypedAnnotatedExpr>),
    Colon(Box<TypedAnnotatedExpr>, Pos<ExprType>),
}

#[derive(Debug, PartialEq)]
pub struct TypedDefinition {
    pub input: Vec<Pos<(Symbol, ExprType)>>,
    pub output: Pos<ExprType>,
    pub name: Pos<Symbol>,
    pub body: TypedAnnotatedExpr,
}

/// Register additional signatures here when built-ins become available.
#[derive(Clone, Debug, PartialEq)]
pub struct FunctionType {
    pub input: Vec<ExprType>,
    pub output: ExprType,
}

/// Retains partially typed trees even when diagnostics were produced.
#[derive(Debug)]
pub struct TypeCheckResult {
    pub definitions: Vec<TypedDefinition>,
    pub errors: Vec<CompilerError>,
}

/// Type a whole program, retaining occurrence snapshots, and independent errors.
/// Function signatures are visible to every body regardless of declaration order.
pub fn definitions(
    definitions: Vec<Definition>,
    interner: &DefaultStringInterner,
) -> TypeCheckResult {
    definitions_with_functions(definitions, interner, HashMap::new())
}

pub fn definitions_with_functions(
    definitions: Vec<Definition>,
    interner: &DefaultStringInterner,
    mut functions: HashMap<Symbol, FunctionType>,
) -> TypeCheckResult {
    let mut result = TypeCheckResult {
        definitions: Vec::new(),
        errors: Vec::new(),
    };
    // Collect every signature before checking any body, including recursive calls.
    for definition in &definitions {
        let signature = FunctionType {
            input: definition
                .input
                .iter()
                .map(|parameter| parameter.v.1.clone())
                .collect(),
            output: definition.output.v.clone(),
        };
        match functions.entry(definition.name.v) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(signature);
            }
            std::collections::hash_map::Entry::Occupied(_) => result.errors.push(
                CompilerError::PositionError("duplicate function name".into(), definition.name.pos),
            ),
        }
    }
    for definition in definitions {
        let mut checker = Checker {
            interner,
            functions: &functions,
            variables: HashMap::new(),
            dimensions: BTreeSet::new(),
            indices: None,
            call_id: 0,
            errors: Vec::new(),
        };
        // Only inputs introduce dimensions before the body. Output annotations
        // are checked afterward and may name dimensions first introduced by a colon.
        for ty in definition.input.iter().map(|p| &p.v.1) {
            checker
                .dimensions
                .extend(ty.shape.iter().flat_map(PolyType::symbols));
        }
        for parameter in &definition.input {
            if checker.variables.contains_key(&parameter.v.0) {
                checker
                    .fail::<()>("duplicate parameter name", parameter.pos)
                    .ok();
            } else {
                checker.check_variable_name(parameter.v.0, parameter.pos);
                checker
                    .variables
                    .insert(parameter.v.0, Some((parameter.v.1.clone(), true)));
            }
        }
        let body = checker.expression(definition.body);
        if let Ok(ty) = checker.value(&body) {
            if !types_match(&ty, &definition.output.v) {
                checker
                    .fail::<()>(
                        "body type does not match the declared return type",
                        body.pos,
                    )
                    .ok();
            }
        }
        result.errors.extend(checker.errors);
        result.definitions.push(TypedDefinition {
            input: definition.input,
            output: definition.output,
            name: definition.name,
            body,
        });
    }
    result
}

impl PolyType {
    fn symbols(&self) -> BTreeSet<String> {
        self.canonical()
            .terms
            .keys()
            .flat_map(|term| term.keys().cloned())
            .collect()
    }

    fn canonical(&self) -> Self {
        let mut terms = BTreeMap::new();
        for (term, coefficient) in &self.terms {
            let term = term
                .iter()
                .filter(|(_, power)| **power != 0)
                .map(|(symbol, power)| (symbol.clone(), *power))
                .collect();
            *terms.entry(term).or_insert(0) += coefficient;
        }
        terms.retain(|_, coefficient| *coefficient != 0);
        Self { terms }
    }

    fn symbol(&self) -> Option<String> {
        let canonical = self.canonical();
        if canonical.terms.len() != 1 {
            return None;
        }
        let (term, coefficient) = canonical.terms.first_key_value()?;
        if *coefficient != 1 || term.len() != 1 {
            return None;
        }
        let (symbol, power) = term.first_key_value()?;
        (*power == 1).then(|| symbol.clone())
    }

    fn substitute(&self, bindings: &BTreeMap<String, PolyType>) -> Self {
        let mut result = Self::new();
        for (term, coefficient) in &self.terms {
            let mut product = Self::constant(*coefficient);
            for (symbol, power) in term {
                let factor = bindings
                    .get(symbol)
                    .cloned()
                    .unwrap_or_else(|| Self::mon(symbol.clone()));
                for _ in 0..*power {
                    product = &product * &factor;
                }
            }
            result = &result + &product;
        }
        result.canonical()
    }
}

/// Replaceable shape matcher: polynomial equality, without solving constraints.
pub fn dimensions_match(left: &PolyType, right: &PolyType) -> bool {
    left.canonical() == right.canonical()
}

pub fn types_match(left: &ExprType, right: &ExprType) -> bool {
    left.scalar == right.scalar && shapes_match(&left.shape, &right.shape)
}

fn shapes_match(left: &[PolyType], right: &[PolyType]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| dimensions_match(a, b))
}

/// Match a function's formal dimension, binding a bare symbol on first use.
/// Compound equations with unbound symbols deliberately require a future solver.
fn match_formal(
    formal: &PolyType,
    actual: &PolyType,
    bindings: &mut BTreeMap<String, PolyType>,
) -> bool {
    if let Some(symbol) = formal.symbol() {
        if let Some(bound) = bindings.get(&symbol) {
            return dimensions_match(bound, actual);
        }
        bindings.insert(symbol, actual.clone());
        return true;
    }
    if formal
        .symbols()
        .iter()
        .any(|symbol| !bindings.contains_key(symbol))
    {
        return false;
    }
    dimensions_match(&formal.substitute(bindings), actual)
}

struct Checker<'a> {
    interner: &'a DefaultStringInterner,
    functions: &'a HashMap<Symbol, FunctionType>,
    variables: HashMap<Symbol, ParsingExprType>,
    dimensions: BTreeSet<String>,
    indices: Option<HashMap<Symbol, PolyType>>,
    call_id: usize,
    errors: Vec<CompilerError>,
}

impl Checker<'_> {
    fn fail<T>(&mut self, message: &str, pos: (usize, usize)) -> Check<T> {
        let error = CompilerError::PositionError(message.into(), pos);
        self.errors.push(error.clone());
        Err(Some(error))
    }

    fn check_variable_name(&mut self, symbol: Symbol, pos: (usize, usize)) {
        if self.functions.contains_key(&symbol) {
            self.fail::<()>("variable name is also a function name", pos)
                .ok();
        }
        if self
            .indices
            .as_ref()
            .is_some_and(|indices| indices.contains_key(&symbol))
        {
            self.fail::<()>("variable name is also an index name", pos)
                .ok();
        }
    }

    fn state(&mut self, symbol: Symbol, pos: (usize, usize)) -> ParsingExprType {
        if !self.variables.contains_key(&symbol) {
            self.check_variable_name(symbol, pos);
            self.variables.insert(symbol, None);
        }
        self.variables[&symbol].clone()
    }

    fn value(&mut self, expression: &TypedAnnotatedExpr) -> Check<ExprType> {
        match &expression.ty {
            Ok(Some((ty, true))) => Ok(ty.clone()),
            Ok(_) => self.fail("expression must have a type and a value", expression.pos),
            Err(_) => Err(None),
        }
    }

    fn expression(&mut self, expression: Pos<Expression>) -> TypedAnnotatedExpr {
        let pos = expression.pos;
        let (expr, ty) = match expression.v {
            Expression::New(dimensions) => {
                let mut invalid = false;
                for dimension in &dimensions {
                    if !dimension.v.symbols().is_subset(&self.dimensions) {
                        self.fail::<()>(
                            "`new` dimensions must use already introduced shape symbols",
                            dimension.pos,
                        )
                        .ok();
                        invalid = true;
                    }
                }
                let ty = if invalid {
                    Err(None)
                } else {
                    Ok(Some((
                        ExprType::new(
                            ScalarType::Unit,
                            dimensions
                                .iter()
                                .map(|dimension| dimension.v.clone())
                                .collect(),
                        ),
                        true,
                    )))
                };
                (TypedExpression::New(dimensions), ty)
            }
            Expression::Literal(literal) => {
                let scalar = match literal {
                    Literal::Float(_) => ScalarType::Float,
                    Literal::Integer(_) => ScalarType::Long,
                    Literal::Boolean(_) => ScalarType::Boolean,
                };
                (
                    TypedExpression::Literal(literal),
                    Ok(Some((ExprType::new(scalar, vec![]), true))),
                )
            }
            Expression::Variable(symbol) => (
                TypedExpression::Variable(symbol),
                Ok(self.state(symbol, pos)),
            ),
            Expression::Colon(value, annotation) => {
                let value = self.expression(*value);
                let ty = self.colon(&value, &annotation);
                (TypedExpression::Colon(Box::new(value), annotation), ty)
            }
            Expression::Call(name, arguments) => {
                let arguments: Vec<_> = arguments
                    .into_iter()
                    .map(|arg| self.expression(arg))
                    .collect();
                let types = self.values(&arguments);
                let signature = self.functions.get(&name.v).cloned();
                let ty = match signature {
                    Some(signature) => types.and_then(|types| self.call(&signature, &types, pos)),
                    None => self.fail("unknown function", name.pos),
                }
                .map(|ty| Some((ty, true)));
                (TypedExpression::Call(name, arguments), ty)
            }
            Expression::InternalCall(operations, arguments) => {
                let arguments: Vec<_> = arguments
                    .into_iter()
                    .map(|arg| self.expression(arg))
                    .collect();
                let ty = if operations.len() != 1 {
                    self.fail("expected one operation per internal call", pos)
                } else {
                    match operations[0] {
                        Operation::Assign => self.assignment(&arguments, pos),
                        Operation::Semicolon => {
                            if arguments.len() != 2 {
                                self.fail("semicolon requires two operands", pos)
                            } else if arguments[0].ty.is_err() || arguments[1].ty.is_err() {
                                Err(None)
                            } else {
                                arguments[1].ty.clone()
                            }
                        }
                        _ => self
                            .values(&arguments)
                            .and_then(|types| self.operation(&operations[0], &types, pos))
                            .map(|ty| Some((ty, true))),
                    }
                };
                (TypedExpression::InternalCall(operations, arguments), ty)
            }
            Expression::IndexExpression(value, indices) => {
                let value = self.expression(*value);
                let ty = self.index(&value, &indices, pos).map(|ty| Some((ty, true)));
                (
                    TypedExpression::IndexExpression(Box::new(value), indices),
                    ty,
                )
            }
            Expression::ComprehensionExpression(prefix, body, output) => {
                return self.comprehension(prefix, *body, output, pos);
            }
        };
        TypedAnnotatedExpr { expr, pos, ty }
    }

    fn values(&mut self, arguments: &[TypedAnnotatedExpr]) -> Check<Vec<ExprType>> {
        let values: Vec<_> = arguments.iter().map(|arg| self.value(arg)).collect();
        if values.iter().any(Result::is_err) {
            Err(None)
        } else {
            Ok(values.into_iter().map(Result::unwrap).collect())
        }
    }

    fn colon(&mut self, value: &TypedAnnotatedExpr, annotation: &Pos<ExprType>) -> Typing {
        let old = match &value.ty {
            Ok(state) => state,
            Err(_) => return Err(None),
        };
        if assignable(value).is_none() && !old.as_ref().is_some_and(|(_, has_value)| *has_value) {
            return self.fail(
                "only a variable can receive a type without having a value",
                value.pos,
            );
        }
        let mut fresh = BTreeSet::new();
        for dimension in &annotation.v.shape {
            let new: BTreeSet<_> = dimension
                .symbols()
                .difference(&self.dimensions)
                .cloned()
                .collect();
            if !new.is_empty() && dimension.symbol().is_none() {
                return self.fail(
                    "a fresh dimension must appear alone, not inside a polynomial",
                    annotation.pos,
                );
            }
            fresh.extend(new);
        }
        if let Some((actual, _)) = old {
            if actual.scalar != annotation.v.scalar
                || actual.shape.len() != annotation.v.shape.len()
            {
                return self.fail(
                    "type annotation does not match expression type",
                    annotation.pos,
                );
            }
            let mut hidden = BTreeMap::new();
            for (expected, actual) in annotation.v.shape.iter().zip(&actual.shape) {
                let matches = match expected.symbol().filter(|s| fresh.contains(s)) {
                    Some(symbol) => {
                        if let Some(previous) = hidden.get(&symbol) {
                            dimensions_match(previous, actual)
                        } else {
                            hidden.insert(symbol, actual.clone());
                            true
                        }
                    }
                    None => dimensions_match(expected, actual),
                };
                if !matches {
                    return self.fail(
                        "type annotation has incompatible dimensions",
                        annotation.pos,
                    );
                }
            }
        }
        self.dimensions.extend(fresh);
        if old.is_none() {
            if let Some(symbol) = assignable(value) {
                // An existing variable's type is never replaced by an alias annotation.
                self.variables.entry(symbol).and_modify(|state| {
                    if state.is_none() {
                        *state = Some((annotation.v.clone(), false));
                    }
                });
            }
        }
        Ok(Some((
            annotation.v.clone(),
            old.as_ref().is_some_and(|(_, has_value)| *has_value),
        )))
    }

    fn assignment(&mut self, arguments: &[TypedAnnotatedExpr], pos: (usize, usize)) -> Typing {
        if arguments.len() != 2 {
            return self.fail("assignment requires two operands", pos);
        }
        let left = &arguments[0];
        let right = self.value(&arguments[1]);
        let target = assignable(left);
        if left.ty.is_err() {
            return Err(None);
        }
        let Some(symbol) = target else {
            return self.fail(
                "assignment target must be a variable or a colon-wrapped variable",
                left.pos,
            );
        };
        let right = right?;
        // The right operand can itself assign to the same variable. Check its current state too.
        let current = self.variables.get(&symbol).cloned().flatten();
        if let Ok(Some((ty, _))) = &left.ty {
            if !types_match(ty, &right) {
                return self.fail("assignment requires an exact type match", pos);
            }
        } else if let Some((ty, _)) = &current {
            if !types_match(ty, &right) {
                return self.fail("assignment cannot change a variable's type", pos);
            }
        }
        let stored_type = current.map(|(ty, _)| ty).unwrap_or(right);
        self.variables.insert(symbol, Some((stored_type, true)));
        Ok(Some((ExprType::new(ScalarType::Unit, vec![]), true)))
    }

    fn call(
        &mut self,
        signature: &FunctionType,
        actual: &[ExprType],
        pos: (usize, usize),
    ) -> Check<ExprType> {
        if signature.input.len() != actual.len() {
            return self.fail("incorrect number of function arguments", pos);
        }
        let mut bindings = BTreeMap::new();
        let mut prefixes = Vec::new();
        // Bind bare formal symbols before comparing compound formal dimensions.
        for (expected, actual) in signature.input.iter().zip(actual) {
            if expected.scalar != actual.scalar || expected.shape.len() > actual.shape.len() {
                return self.fail("function argument has an incompatible type or rank", pos);
            }
            let split = actual.shape.len() - expected.shape.len();
            prefixes.push(&actual.shape[..split]);
            for (formal, actual) in expected.shape.iter().zip(&actual.shape[split..]) {
                if formal.symbol().is_some() && !match_formal(formal, actual, &mut bindings) {
                    return self.fail("function argument dimensions do not match", pos);
                }
            }
        }
        for (expected, actual) in signature.input.iter().zip(actual) {
            let split = actual.shape.len() - expected.shape.len();
            for (formal, actual) in expected.shape.iter().zip(&actual.shape[split..]) {
                if !match_formal(formal, actual, &mut bindings) {
                    return self.fail("function argument dimensions do not match (compound equations are not solved yet)", pos);
                }
            }
        }
        let prefix = prefixes
            .iter()
            .max_by_key(|prefix| prefix.len())
            .copied()
            .unwrap_or(&[]);
        for other in &prefixes {
            if !shapes_match(&prefix[prefix.len() - other.len()..], other) {
                return self.fail("broadcast prefixes must match when aligned at the end", pos);
            }
        }
        self.call_id += 1;
        for symbol in signature.output.shape.iter().flat_map(PolyType::symbols) {
            bindings
                .entry(symbol.clone())
                .or_insert_with(|| PolyType::mon(format!("#call{}:{symbol}", self.call_id)));
        }
        let mut shape = prefix.to_vec();
        shape.extend(
            signature
                .output
                .shape
                .iter()
                .map(|dimension| dimension.substitute(&bindings)),
        );
        Ok(ExprType::new(signature.output.scalar, shape))
    }

    fn operation(
        &mut self,
        operation: &Operation,
        actual: &[ExprType],
        pos: (usize, usize),
    ) -> Check<ExprType> {
        use Operation::*;
        let unary = matches!(operation, UnaryPlus | UnaryMinus | UnaryBang);
        if actual.len() != if unary { 1 } else { 2 } {
            return self.fail("incorrect number of operator operands", pos);
        }
        let scalar = actual[0].scalar;
        if actual.iter().any(|ty| ty.scalar != scalar) {
            return self.fail("operator operands must have the same scalar type", pos);
        }
        let output_scalar = match operation {
            And | Or | UnaryBang if scalar == ScalarType::Boolean => ScalarType::Boolean,
            Eq | Neq => ScalarType::Boolean,
            Leq | Lt | Geq | Gt if matches!(scalar, ScalarType::Float | ScalarType::Long) => {
                ScalarType::Boolean
            }
            Plus | Minus | Times | Div | UnaryPlus | UnaryMinus
                if matches!(scalar, ScalarType::Float | ScalarType::Long) =>
            {
                scalar
            }
            At if scalar == ScalarType::Float => ScalarType::Float,
            _ => return self.fail("operator does not accept this scalar type", pos),
        };
        let signature = if matches!(operation, At) {
            let n = PolyType::mon("N".into());
            let m = PolyType::mon("M".into());
            let k = PolyType::mon("K".into());
            FunctionType {
                input: vec![
                    ExprType::new(scalar, vec![n.clone(), m.clone()]),
                    ExprType::new(scalar, vec![m, k.clone()]),
                ],
                output: ExprType::new(scalar, vec![n, k]),
            }
        } else {
            FunctionType {
                input: actual
                    .iter()
                    .map(|_| ExprType::new(scalar, vec![]))
                    .collect(),
                output: ExprType::new(output_scalar, vec![]),
            }
        };
        self.call(&signature, actual, pos)
    }

    fn index(
        &mut self,
        value: &TypedAnnotatedExpr,
        indices: &[Pos<Symbol>],
        pos: (usize, usize),
    ) -> Check<ExprType> {
        let value = self.value(value);
        if self.indices.is_none() {
            return self.fail(
                "symbolic indexing is only allowed inside a comprehension",
                pos,
            );
        }
        let value = value?;
        if value.shape.len() != indices.len() {
            return self.fail("indexing must consume every dimension", pos);
        }
        let mut bindings = self.indices.clone().unwrap();
        for (index, extent) in indices.iter().zip(&value.shape) {
            if let Some(bound) = bindings.get(&index.v) {
                if !dimensions_match(bound, extent) {
                    return self.fail("index is used with incompatible extents", index.pos);
                }
            } else {
                if self.functions.contains_key(&index.v) || self.variables.contains_key(&index.v) {
                    return self.fail("index name is also a function or variable name", index.pos);
                }
                bindings.insert(index.v, extent.clone());
            }
        }
        self.indices = Some(bindings);
        Ok(ExprType::new(value.scalar, vec![]))
    }

    fn comprehension(
        &mut self,
        prefix: Option<Box<Pos<Expression>>>,
        body: Pos<Expression>,
        output: Vec<Pos<Symbol>>,
        pos: (usize, usize),
    ) -> TypedAnnotatedExpr {
        // Keep a typed placeholder containing the original structure on unsupported nested nodes.
        if self.indices.is_some() {
            let ty = self.fail("nested comprehensions are not implemented", pos);
            return TypedAnnotatedExpr {
                expr: unvisited_comprehension(prefix, body, output),
                pos,
                ty,
            };
        }
        let prefix = prefix.map(|prefix| {
            let ty = match &prefix.v {
                Expression::Variable(symbol) if self.functions.contains_key(symbol) => Ok(None),
                _ => self.fail("reduction prefix must name a function", prefix.pos),
            };
            TypedAnnotatedExpr {
                pos: prefix.pos,
                expr: unvisited(prefix.v),
                ty,
            }
        });
        self.indices = Some(HashMap::new());
        let body = self.expression(body);
        let indices = self.indices.take().unwrap();
        let body_type = self.value(&body);
        let mut ty = body_type.and_then(|body_type| {
            if !body_type.shape.is_empty() {
                return self.fail("comprehension body must have a scalar type (empty shape)", body.pos);
            }
            if prefix.as_ref().is_some_and(|prefix| prefix.ty.is_err()) { return Err(None); }
            let mut seen = HashSet::new();
            let mut dimensions = Vec::new();
            let mut invalid = false;
            for index in &output {
                if !seen.insert(index.v) {
                    self.fail::<()>("duplicate comprehension output index", index.pos).ok();
                    invalid = true;
                } else if let Some(extent) = indices.get(&index.v) {
                    dimensions.push(extent.clone());
                } else {
                    self.fail::<()>("output index is not bound in the comprehension body", index.pos).ok();
                    invalid = true;
                }
            }
            if invalid { return Err(None); }
            let mut omitted: Vec<_> = indices.iter().filter(|(symbol, _)| !seen.contains(symbol)).collect();
            omitted.sort_by_key(|(symbol, _)| self.interner.resolve(**symbol).unwrap_or(""));
            dimensions.extend(omitted.iter().map(|(_, extent)| (*extent).clone()));
            let mut result = ExprType::new(body_type.scalar, dimensions);
            if let Some(prefix) = &prefix {
                let TypedExpression::Variable(symbol) = prefix.expr else { unreachable!() };
                let signature = self.functions[&symbol].clone();
                for _ in omitted.iter().rev() {
                    let previous_shape = result.shape.clone();
                    result = self.call(&signature, &[result], prefix.pos)?;
                    if !shapes_match(&result.shape, &previous_shape[..previous_shape.len() - 1]) {
                        return self.fail("a reduction must consume one trailing axis and return a scalar for that axis", prefix.pos);
                    }
                }
            }
            Ok(Some((result, true)))
        });
        if body.ty.is_err() {
            ty = Err(None);
        }
        TypedAnnotatedExpr {
            expr: TypedExpression::ComprehensionExpression(
                prefix.map(Box::new),
                Box::new(body),
                output,
            ),
            pos,
            ty,
        }
    }
}

fn assignable(expression: &TypedAnnotatedExpr) -> Option<Symbol> {
    match &expression.expr {
        TypedExpression::Variable(symbol) => Some(*symbol),
        TypedExpression::Colon(value, _) => assignable(value),
        _ => None,
    }
}

// Preserve unsupported subtrees for diagnostics without applying their effects.
fn unvisited_comprehension(
    prefix: Option<Box<Pos<Expression>>>,
    body: Pos<Expression>,
    output: Vec<Pos<Symbol>>,
) -> TypedExpression {
    TypedExpression::ComprehensionExpression(
        prefix.map(|p| Box::new(unvisited_node(*p))),
        Box::new(unvisited_node(body)),
        output,
    )
}

fn unvisited_node(expression: Pos<Expression>) -> TypedAnnotatedExpr {
    TypedAnnotatedExpr {
        expr: unvisited(expression.v),
        pos: expression.pos,
        ty: Err(None),
    }
}

fn unvisited(expression: Expression) -> TypedExpression {
    match expression {
        Expression::New(dimensions) => TypedExpression::New(dimensions),
        Expression::Literal(value) => TypedExpression::Literal(value),
        Expression::Variable(symbol) => TypedExpression::Variable(symbol),
        Expression::Colon(value, ty) => {
            TypedExpression::Colon(Box::new(unvisited_node(*value)), ty)
        }
        Expression::Call(name, args) => {
            TypedExpression::Call(name, args.into_iter().map(unvisited_node).collect())
        }
        Expression::InternalCall(ops, args) => {
            TypedExpression::InternalCall(ops, args.into_iter().map(unvisited_node).collect())
        }
        Expression::IndexExpression(value, indices) => {
            TypedExpression::IndexExpression(Box::new(unvisited_node(*value)), indices)
        }
        Expression::ComprehensionExpression(prefix, body, output) => {
            unvisited_comprehension(prefix, *body, output)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::Lexer, parser, pretyper};

    fn check(source: &str) -> TypeCheckResult {
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let (mut lexer, errors) = Lexer::new(source, |name| interner.get_or_intern(name));
        assert!(errors.is_empty(), "{errors:?}");
        let parsed = parser::expr(&mut lexer).unwrap();
        let definitions = parsed
            .into_iter()
            .map(|pair| pretyper::definition(pair, &interner).unwrap())
            .collect();
        super::definitions(definitions, &interner)
    }

    fn valid(source: &str) -> TypeCheckResult {
        let result = check(source);
        assert!(result.errors.is_empty(), "{source}\n{:?}", result.errors);
        result
    }

    fn invalid(source: &str, message: &str) -> TypeCheckResult {
        let result = check(source);
        assert!(
            result
                .errors
                .iter()
                .any(|CompilerError::PositionError(text, _)| text.contains(message)),
            "{source}\n{:?}",
            result.errors
        );
        result
    }

    fn operands(expression: &TypedAnnotatedExpr) -> &[TypedAnnotatedExpr] {
        match &expression.expr {
            TypedExpression::InternalCall(_, arguments) => arguments,
            _ => panic!("expected internal call"),
        }
    }

    #[test]
    fn new_constructs_unit_values_with_polynomial_shapes() {
        for (source, shape) in [
            ("def f(): unit() as (new())", vec![]),
            ("def f(): unit(1) as (new(1))", vec![PolyType::constant(1)]),
            ("def f(): unit(5) as (new(5))", vec![PolyType::constant(5)]),
            ("def f(): unit(0) as (new(0))", vec![PolyType::constant(0)]),
            (
                "def f(a: float(N,M)): unit(N,M) as (new(N,M))",
                vec![PolyType::mon("N".into()), PolyType::mon("M".into())],
            ),
        ] {
            let result = valid(source);
            assert_eq!(
                result.definitions[0].body.ty,
                Ok(Some((ExprType::new(ScalarType::Unit, shape), true)))
            );
            assert!(matches!(
                result.definitions[0].body.expr,
                TypedExpression::New(_)
            ));
        }
        valid("def f(a: float(N)): unit(2*N) as (new(N+N))");
        valid("def f(a: float(N)): unit(N) as (new(+N + 2 - 2))");
        valid("def f(a: float(N)): unit(N) as (new(N): unit(N))");
        valid("def f(a: float(N)): unit(M) as (a: float(M); new(M))");
        invalid(
            "def f(): unit(N) as (new(N))",
            "already introduced shape symbols",
        );
        // An ordinary integer variable does not introduce a shape symbol.
        invalid(
            "def f(N: int()): unit(N) as (new(N))",
            "already introduced shape symbols",
        );
        invalid("def f(): unit() as (unit)", "must have a type and a value");
    }

    #[test]
    fn new_domains_bind_comprehension_extents() {
        valid("def f(): float(5) as (domain = new(5); {domain[i]; 1.0 -> [i]})");
        valid("def f(a: float(N,M)): bool(M,N) as ({new(N,M)[i,j]; true -> [j,i]})");
        valid("def f(a: float(N)): unit(N) as ({new(N)[i]})");
        valid("def f(a: float(N)): bool(N) as (new(N) == new())");
        // `new` itself does not broadcast to the declared output shape.
        invalid("def f(): unit(5) as (new())", "declared return type");
        invalid(
            "def f(): unit(5) as ({new(5)})",
            "body must have a scalar type",
        );
    }

    #[test]
    fn snapshots_left_to_right_state_and_returns_unit_from_assignment() {
        let result = valid("def f(): int() as (a; a: int(); a = 1; a = 2; a)");
        let last = operands(&result.definitions[0].body);
        assert_eq!(
            last[1].ty,
            Ok(Some((ExprType::new(ScalarType::Long, vec![]), true)))
        );
        let reassignment = operands(&last[0]);
        assert_eq!(
            reassignment[1].ty,
            Ok(Some((ExprType::new(ScalarType::Unit, vec![]), true)))
        );
        let assignment = operands(&reassignment[0]);
        assert_eq!(
            operands(&assignment[1])[0].ty,
            Ok(Some((ExprType::new(ScalarType::Long, vec![]), false)))
        );
        let declaration = operands(&assignment[0]);
        assert_eq!(declaration[0].ty, Ok(None));
        let TypedExpression::Colon(variable, _) = &declaration[1].expr else {
            panic!()
        };
        assert_eq!(variable.ty, Ok(None));
        valid("def f(): unit() as (a: float(); new())");
        valid("def f(): int() as ((a; 1): int())");
        invalid(
            "def f(): unit() as ((a; b): int(); new())",
            "only a variable",
        );
        invalid(
            "def f(): int() as (a: int(); a)",
            "must have a type and a value",
        );
        invalid(
            "def f(): int() as (a: int(); a + 1)",
            "must have a type and a value",
        );
        invalid("def f(): int() as (1.0)", "declared return type");
    }

    #[test]
    fn assignments_are_exact_and_failed_assignments_preserve_state() {
        let result = invalid("def f(): int() as (a = 1; a = true; a)", "exact type match");
        assert_eq!(
            operands(&result.definitions[0].body)[1].ty,
            Ok(Some((ExprType::new(ScalarType::Long, vec![]), true)))
        );
        invalid("def f(): unit() as (1 = 2)", "assignment target");
        invalid("def f(): unit() as (a = b)", "must have a type and a value");
        invalid(
            "def f(): unit() as (a = (a = true; 1))",
            "cannot change a variable's type",
        );
        invalid(
            "def f(a: float(N)): unit() as (a = 1.0)",
            "exact type match",
        );
        valid("def f(): int() as ((a: int()) = 1; a)");
        invalid(
            "def f(): int() as (a = b : int(); a = 1; a)",
            "must have a type and a value",
        );
    }

    #[test]
    fn colons_hide_fresh_dimensions_without_changing_variables() {
        let result = valid("def f(a: float(N)): float(N) as (a: float(M); a)");
        let args = operands(&result.definitions[0].body);
        assert_eq!(
            args[0].ty,
            Ok(Some((
                ExprType::new(ScalarType::Float, vec![PolyType::mon("M".into())]),
                true
            )))
        );
        assert_eq!(
            args[1].ty,
            Ok(Some((
                ExprType::new(ScalarType::Float, vec![PolyType::mon("N".into())]),
                true
            )))
        );
        invalid(
            "def f(a: float(N), b: float(M)): unit() as (a: float(M); new())",
            "incompatible dimensions",
        );
        invalid(
            "def f(a: float(N)): unit() as (a: float(2*M); new())",
            "fresh dimension",
        );
        valid("def f(a: float(N)): float(N) as (b = a: float(M); b = b; a)");
        invalid(
            "def f(a: float(N)): unit() as (a: float(M); a: float(M); new())",
            "incompatible dimensions",
        );
        valid("def f(a: float(N,N)): unit() as (a: float(M,M); new())");
        invalid(
            "def f(a: float(N,K)): unit() as (a: float(M,M); new())",
            "incompatible dimensions",
        );
    }

    #[test]
    fn output_dimensions_do_not_preintroduce_body_symbols() {
        valid("def f(a: float(N)): float(M) as (a: float(M))");
        valid("def f(a: float(N)): float(M) as (b = a: float(M); b: float(M))");
        // An input dimension is still rigid, even when also named in the output.
        invalid(
            "def f(a: float(N), b: float(M)): float(M) as (a: float(M))",
            "incompatible dimensions",
        );
        // The declared output still requires an exact match after checking the body.
        invalid(
            "def f(a: float(N)): float(M) as (a)",
            "declared return type",
        );
    }

    #[test]
    fn forward_calls_recursion_and_duplicates() {
        valid("def f(a: int()): int() as (g(a)) def g(b: int()): int() as (f(b))");
        valid("def f(a: int()): int() as (f(a))");
        invalid(
            "def f(): int() as (1) def f(): int() as (2)",
            "duplicate function",
        );
        invalid(
            "def f(a: int(), a: int()): int() as (a)",
            "duplicate parameter",
        );
        invalid("def f(): int() as (missing())", "unknown function");
        invalid("def f(): int() as (f(1))", "number of function arguments");
    }

    #[test]
    fn broadcasts_trailing_prefixes_without_singleton_expansion() {
        valid("def f(a: float(B,K), b: float(K)): float(B,K) as (a+b)");
        valid("def f(a: float(B,K), b: float(B,K)): float(B,K) as (a+b)");
        valid("def f(a: float(B,K)): float(B,K) as (a+1.0)");
        invalid(
            "def f(a: float(B,K), b: float(1,K)): float(B,K) as (a+b)",
            "broadcast prefixes",
        );
        invalid(
            "def f(a: float(B,C), b: float(B)): float(B,C) as (a+b)",
            "broadcast prefixes",
        );
        valid("def f(a: float(B,C), b: float(C)): float(B,C) as (a+b)");
        valid(
            "def add(a: float(), b: float()): float() as (a+b) def f(a: float(B,C), b: float(C)): float(B,C) as (add(a,b))",
        );
        valid(
            "def g(a: float(L)): float(2*L) as (g(a)) def f(a: float(B,K)): float(B,2*K) as (g(a))",
        );
    }

    #[test]
    fn instantiates_function_dimensions_on_each_call_and_matches_polynomials() {
        valid(
            "def id(a: float(N)): float(N) as (a) def f(a: float(K), b: float(M)): float(M) as (id(a); id(b))",
        );
        valid("def f(a: float(N+N)): float(2*N) as (a)");
        valid("def f(a: float(N-N)): float(0) as (a)");
        valid(
            "def g(a: float(N+N), b: float(N)): float(N) as (b) def f(a: float(2*K), b: float(K)): float(K) as (g(a,b))",
        );
        invalid(
            "def g(a: float(2*N)): float(2*N) as (a) def f(a: float(6)): float(6) as (g(a))",
            "compound equations",
        );
    }

    #[test]
    fn operator_signatures_and_matrix_multiplication() {
        for expression in ["1+2", "1-2", "1*2", "1/2", "+1", "-1"] {
            valid(&format!("def f(): int() as ({expression})"));
        }
        for expression in [
            "1==2",
            "1!=2",
            "1<2",
            "1<=2",
            "1>2",
            "1>=2",
            "true==false",
            "new()==new()",
            "true&&false",
            "true||false",
            "!true",
        ] {
            valid(&format!("def f(): bool() as ({expression})"));
        }
        invalid("def f(): float() as (1+2.0)", "same scalar type");
        invalid("def f(): bool() as (true<false)", "does not accept");
        invalid("def f(): bool() as (!1)", "does not accept");
        valid("def f(a: float(N,M), b: float(M,K)): float(N,K) as (a@b)");
        valid("def f(a: float(2,3), b: float(3,4)): float(2,4) as (a@b)");
        valid("def f(a: float(B,N,M), b: float(M,K)): float(B,N,K) as (a@b)");
        valid("def f(a: float(N,M), b: float(B,M,K)): float(B,N,K) as (a@b)");
        valid("def f(a: float(B,N,M), b: float(B,M,K)): float(B,N,K) as (a@b)");
        valid("def f(a: float(B,C,N,M), b: float(C,M,K)): float(B,C,N,K) as (a@b)");
        invalid(
            "def f(a: float(B,N,M), b: float(C,M,K)): float(B,N,K) as (a@b)",
            "broadcast prefixes",
        );
        invalid(
            "def f(a: float(N,M), b: float(M)): float(N) as (a@b)",
            "incompatible type or rank",
        );
        invalid(
            "def f(a: float(N), b: float(N)): float() as (a@b)",
            "incompatible type or rank",
        );
        invalid(
            "def f(a: float(N,M), b: float(L,K)): float(N,K) as (a@b)",
            "dimensions do not match",
        );
        invalid(
            "def f(a: int(N,M), b: int(M,K)): int(N,K) as (a@b)",
            "does not accept",
        );
        valid("def f(a: float(N), b: float(N)): bool(N) as (a<b)");
    }

    #[test]
    fn comprehension_indexing_and_output_order() {
        valid("def f(a: float(I,J,K)): float(I,J,K) as ({a[i,j,k]})");
        valid("def f(a: float(I,J,K)): float(K,I,J) as ({a[i,j,k] -> [k]})");
        valid("def f(a: float(I,J,K)): float(K,J,I) as ({a[i,j,k] -> [k,j,i]})");
        valid("def f(a: float(I,J,K)): float(I,J,K) as ({a[i,j,k] -> []})");
        valid("def f(a: float(N,N)): float(N) as ({a[i,i]})");
        valid("def f(a: float(N), b: float(N)): float(N) as ({a[i]*b[i]})");
        invalid(
            "def f(a: float(N,K)): float(N) as ({a[i,i]})",
            "incompatible extents",
        );
        invalid(
            "def f(a: float(N), b: float(K)): float(N) as ({a[i]*b[i]})",
            "incompatible extents",
        );
        invalid(
            "def f(a: float(N)): float() as (a[i])",
            "only allowed inside",
        );
        invalid(
            "def f(a: float(N,K)): float(N) as ({a[i]})",
            "consume every dimension",
        );
        invalid(
            "def f(a: float(N)): float(N) as ({a[i] -> [j]})",
            "not bound",
        );
        invalid(
            "def f(a: float(N)): float(N) as ({a[i] -> [i,i]})",
            "duplicate comprehension output",
        );
    }

    #[test]
    fn comprehension_bodies_must_be_scalars() {
        let result = invalid(
            "def f(a: float(N)): float(N) as ({a})",
            "comprehension body must have a scalar type",
        );
        assert_eq!(result.errors.len(), 1);
        assert!(matches!(result.definitions[0].body.ty, Err(Some(_))));
        invalid(
            "def f(a: float(N)): float(N) as ({a[i]; a -> [i]})",
            "comprehension body must have a scalar type",
        );
        invalid(
            "def sum(a: float(N)): float() as (sum{a[i]}) def f(a: float(N)): float() as (sum{a})",
            "comprehension body must have a scalar type",
        );
        valid("def f(): int() as ({1})");
        valid("def f(a: float(N)): float(N) as ({a[i]})");
        valid("def f(): bool() as ({true})");
        valid("def f(): unit() as ({new()})");
    }

    #[test]
    fn reduction_calls_require_vector_to_scalar_functions() {
        let sum = "def sum(a: float(N)): float() as (sum{a[i]}) ";
        valid(&format!(
            "{sum} def f(a: float(I,J,K)): float() as (sum{{a[i,j,k]}})"
        ));
        valid(&format!(
            "{sum} def f(a: float(I,J,K)): float(K) as (sum{{a[i,j,k] -> [k]}})"
        ));
        // The trailing axis matches; the next reduction must reject extent 2.
        let result = invalid(
            "def sum(a: float(3)): float() as (sum{a[i]}) def f(a: float(2,3)): float() as (sum{a[i,j]})",
            "dimensions do not match",
        );
        assert_eq!(result.errors.len(), 1);
        invalid(
            "def id(a: float()): float() as (a) def f(a: float(N)): float() as (id{a[i]})",
            "consume one trailing axis",
        );
        invalid(
            "def f(a: float(N)): float() as (sum{a[i]})",
            "prefix must name a function",
        );
        invalid(
            "def f(a: float(N)): float(N) as (1{a[i]})",
            "prefix must name a function",
        );
    }

    #[test]
    fn reductions_visit_the_last_axis_first() {
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let sum = interner.get_or_intern("sum");
        let a = interner.get_or_intern("a");
        let i = interner.get_or_intern("i");
        let j = interner.get_or_intern("j");
        let functions = HashMap::from([(
            sum,
            FunctionType {
                input: vec![ExprType::new(
                    ScalarType::Float,
                    vec![PolyType::constant(3)],
                )],
                output: ExprType::new(ScalarType::Float, vec![]),
            },
        )]);
        let mut checker = Checker {
            interner: &interner,
            functions: &functions,
            variables: HashMap::from([(
                a,
                Some((
                    ExprType::new(
                        ScalarType::Float,
                        vec![PolyType::constant(2), PolyType::constant(3)],
                    ),
                    true,
                )),
            )]),
            dimensions: BTreeSet::new(),
            indices: None,
            call_id: 0,
            errors: Vec::new(),
        };
        let pos = (0, 1);
        let body = Pos {
            v: Expression::IndexExpression(
                Box::new(Pos {
                    v: Expression::Variable(a),
                    pos,
                }),
                vec![Pos { v: i, pos }, Pos { v: j, pos }],
            ),
            pos,
        };
        let result = checker.comprehension(
            Some(Box::new(Pos {
                v: Expression::Variable(sum),
                pos,
            })),
            body,
            vec![],
            pos,
        );
        assert!(result.ty.is_err());
        // Extent 3 succeeds before extent 2 fails. Reversing the order would yield zero calls.
        assert_eq!(checker.call_id, 1);
        assert_eq!(checker.errors.len(), 1);
    }

    #[test]
    fn nested_comprehensions_are_explicitly_not_implemented() {
        let result = invalid(
            "def f(a: float(N)): float(N) as ({{a[i]}})",
            "nested comprehensions are not implemented",
        );
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.definitions[0].body.ty, Err(None));
        let TypedExpression::ComprehensionExpression(_, inner, _) =
            &result.definitions[0].body.expr
        else {
            panic!()
        };
        assert!(matches!(inner.ty, Err(Some(_))));
    }

    #[test]
    fn name_collisions_are_fatal_and_reassignment_is_allowed() {
        let result = invalid(
            "def i(): int() as (1) def f(i: float(N)): float(N) as ({i[i]})",
            "variable name is also a function name",
        );
        assert!(
            result
                .errors
                .iter()
                .any(|CompilerError::PositionError(message, _)| message
                    == "index name is also a function or variable name")
        );
        let result = invalid(
            "def f(): int() as (f = 1; f = 2; f)",
            "variable name is also a function name",
        );
        assert_eq!(result.errors.len(), 1);
        invalid(
            "def f(a: float(N)): float(N) as ({a[i]; i = 1; a[i]})",
            "variable name is also an index name",
        );
        invalid(
            "def i(): int() as (1) def f(a: float(N)): float(N) as ({a[i]})",
            "index name is also a function or variable name",
        );
        invalid(
            "def f(a: float(N)): float(N) as ({a[a]})",
            "index name is also a function or variable name",
        );
        valid("def f(): int() as (a = 1; a = 2; a)");
    }

    #[test]
    fn reports_independent_errors_and_marks_dependents_without_duplicates() {
        let result = invalid(
            "def f(): int() as ((1+true); (false+new()); 1)",
            "same scalar type",
        );
        assert_eq!(result.errors.len(), 2);
        assert_eq!(result.definitions[0].body.ty, Err(None));
        for CompilerError::PositionError(_, (start, end)) in result.errors {
            assert!(start < end);
        }
    }

    #[test]
    fn accepts_registered_builtin_signatures() {
        let mut interner: DefaultStringInterner = DefaultStringInterner::new();
        let identity = interner.get_or_intern("identity");
        let (mut lexer, _) = Lexer::new("def f(): int() as (identity(1))", |name| {
            interner.get_or_intern(name)
        });
        let parsed = parser::expr(&mut lexer).unwrap();
        let definitions = parsed
            .into_iter()
            .map(|pair| pretyper::definition(pair, &interner).unwrap())
            .collect();
        let scalar = ExprType::new(ScalarType::Long, vec![]);
        let result = definitions_with_functions(
            definitions,
            &interner,
            HashMap::from([(
                identity,
                FunctionType {
                    input: vec![scalar.clone()],
                    output: scalar,
                },
            )]),
        );
        assert!(result.errors.is_empty(), "{:?}", result.errors);
    }
}
