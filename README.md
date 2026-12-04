# OxTorch

OxTorch is a statically shape-typed language for tensor programming that transpiles to PyTorch.

## TODO

- [x] switch to interning strings
- [x] switch to enum for ops
- [x] add positional information for tokens and the parse tree to print nice errors
- [x] add nice print errors
- [ ] simplify the escaping code.
- [x] add typechecking
- [x] transpile checked programs to PyTorch

## Generate PyTorch

```sh
cargo run --quiet -- example/transpile.ot > /tmp/transpiled.py
```

The output is ordinary Python with `import torch`, plain functions, and a
signature docstring for each function. Type annotations are erased. There are
no generated runtime checks, shape solvers, function wrappers, or input conversions.
PyTorch handles broadcasting directly. `@` is matrix-matrix multiplication;
both operands must have at least two dimensions, with leading batch axes allowed.

Comprehensions become nested `torch.stack` calls around Python list
comprehensions. Output indices determine the outer axes; omitted indices follow
in alphabetical order. Reduction prefixes are called on each omitted axis,
starting with the last. There are no einsum or other pattern optimizations yet.
Indexing uses trailing axes (`a[..., i, j]`) to preserve leading batch axes.
An empty iteration axis produces PyTorch's normal `torch.stack([])` error.

Unit values, including `new`, erase to `None`. Loop bounds come directly from
input tensor axes or ordinary arithmetic on those extents. Shapes with no
available tensor extent produce a compile-time diagnostic rather than adding
runtime inference.

## Add a built-in

Add a `BuiltinFunction` to `builtins()` in `src/transpile.rs`, specifying its
OxTorch name, type signature, and Python target, such as `torch.sin`. The type
checker receives the signature, and the transpiler substitutes the target at
call sites. The default registry is empty. Targets should already implement
the expected PyTorch broadcasting behavior.

Run `cargo test` for compiler tests and generated-source checks. When `python3`
has PyTorch installed, execution tests also cover results, native broadcasting,
comprehensions, gradients, and PyTorch's empty-stack error.
