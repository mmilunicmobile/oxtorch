# Type Specification

To understand the type system, first we need to specify the evaluation order. Once in an expression, all expressions evaluate their children eagerly in a left to right manner. For example, in `((3 + 7) + (1 + 2)) + (4 + 5)`, first `3 + 7` will be evaluated as `10`, then `1 + 2` as `3`, then `10 + 3` as `13`, then `4 + 5` as `9` and finally `13 + 9` as `22`.

Notably, in this language, types contain information about if an expression has a value yet, which changes at different points in the code, so this evaluation order is important.

An expression is one of the following:

1. A type shape expression
2. A value expression
`
We will start with type shape expressions.

A type shape expession is only parsed when we are in a location where we expect a type (the right side of a `:`).

1. a variable
2. a combination of other shape expressions via + or * along with integer literals

In the case where a variable appears by itself, it is essentially a variable that can just take on any natural number as a value.

A value expression has the four following properties:

1. optinoally a scalar type
2. optionally a shape which is a tuple of shape expressions (this and 1 are tied to eachother)
3. is or is not assignable dependent on if it had a type yet

As type parsing occurs, the intrinsic type of a value is updated. By the end, all values will have types and values.

Note, all operators except for a small number only accept arguments on bothsides that already have values.

The following exceptions:

- `=` will take anything on the left and update its type based on the right value, if the left already has a type, it will ensure that its type matches that of the right
- `:` will take anything on the left if it has no type, and will take anything on the left that matches the type expression on the right.  the right of it must be a compatible type expression. a compatible type expression is one whos variables are all either identical or unassigned. being assigned just makes you assigned.

## Unit iteration domains

`new(d1, ..., dn)` constructs a unit value with the given shape. Its arguments
are shape polynomials, using integer literals, previously introduced dimension
symbols, `+`, `-`, `*`, and unary signs. They are not ordinary value expressions,
and the constructor does not broadcast. Dimensions named only in the declared
return type have not yet been introduced.

Examples: `new()` has type `unit()`, `new(5)` has type `unit(5)`, and
`new(N + N)` has type `unit(2 * N)` when `N` has already been introduced.
`new()` replaces the former `unit` value literal; `unit(...)` remains type syntax.

A unit domain supplies extents for symbolic comprehension indices:

```text
def ones(a: float(N)): float(N) as (
    domain = new(N);
    {domain[i]; 1.0 -> [i]}
)
```

Each indexed element is the scalar unit value. Index identifiers bind iteration
extents; they do not provide integer coordinate values.

## Matrix multiplication

`@` has the signature `float(N, M), float(M, K) -> float(N, K)` and
transpiles directly to PyTorch's `@`. Both operands must have at least two
dimensions. Leading dimensions broadcast using the normal call rules:
`float(B, N, M) @ float(M, K)` and
`float(N, M) @ float(B, M, K)` both have type `float(B, N, K)`.
Matrix-vector and vector-vector multiplication are not accepted.
