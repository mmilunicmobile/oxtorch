# OxTorch

OxTorch is a compiler for a statically shape-typed tensor language. It checks
function signatures, scalar types, and symbolic tensor dimensions, then
transpiles valid programs into ordinary Python functions using PyTorch.
For example, a transpose takes `float(N,M)` and returns `float(M,N)`;
incompatible operators or return shapes produce source-position diagnostics.

The compiler writes Python source. To compute results, import that generated
module and call its functions with PyTorch tensors.

## Requirements

- A current stable Rust toolchain with Cargo (the project uses Rust edition 2024).
- Python 3.10 or later (`python3`) for generated-source syntax tests and execution.
- PyTorch with `torch.vmap` for executing generated programs and the optional tensor execution tests.
  Compiling OxTorch to Python does not require PyTorch.

Run the commands below from the repository root. To set up an optional Python
virtual environment for execution:

```sh
python3 -m venv .venv
source .venv/bin/activate
python3 -m pip install torch
```

## Quick start: compile and run

The included `example/transpile.ot` defines transpose, matrix multiplication,
and an all-ones vector. Its transpose definition is:

```text
def transpose(a: float(N,M)): float(M,N) as (
    {a[i,j] -> [j,i]}
)
```

Build the compiler and compile that example:

```sh
cargo build
cargo run --quiet -- example/transpile.ot --output target/transpiled.py
```

A successful compilation exits with status 0 and writes `target/transpiled.py`.
The generated file includes a shared broadcasting helper. Beneath that helper,
the transpose definition looks like this:

```python
@_ox_broadcast((2,), False)
def transpose(a):
    """transpose(a: float(N,M)): float(M,N)"""
    return torch.stack([torch.stack([torch.as_tensor(a[..., i, j]) for i in range(a.shape[-2])], dim=-1) for j in range(a.shape[-1])], dim=-2)
```

With PyTorch installed, run the generated functions and check their results:

```sh
python3 - <<'PYTHON'
import sys
sys.path.insert(0, 'target')
import torch
from transpiled import transpose, matmul, ones

a = torch.arange(6.0).reshape(2, 3)
print(transpose(a))
torch.testing.assert_close(transpose(a), a.T)
torch.testing.assert_close(matmul(a, torch.ones(3, 2)), a @ torch.ones(3, 2))
torch.testing.assert_close(ones(a[0]), torch.ones(3))
print('All example checks passed.')
PYTHON
```

Expected output:

```text
tensor([[0., 3.],
        [1., 4.],
        [2., 5.]])
All example checks passed.
```

## Command-line usage

```text
oxtorch [OPTIONS] <INPUT>

Arguments:
  <INPUT>                OxTorch source file

Options:
  -o, --output <OUTPUT>  Write Python to this file (defaults to stdout)
      --no-pretty        Print plain diagnostics without colors or source snippets
  -h, --help             Print help
  -V, --version          Print version
```

Use `cargo run --` to invoke the compiler during development, or
`./target/debug/oxtorch` after `cargo build`:

```sh
cargo run --quiet -- example/transpile.ot -o target/transpiled.py
cargo run --quiet -- example/transpile.ot > target/transpiled.py
cargo run --quiet -- example/transpile.ot --no-pretty
cargo run -- --help
./target/debug/oxtorch example/transpile.ot -o target/transpiled.py
```

Python goes to stdout when `--output` is omitted. Compiler diagnostics go to
stderr; compilation and I/O failures return status 1, and invalid CLI arguments
return status 2. An existing output file is preserved when compilation fails.

For example, save this invalid program as `target/type-error.ot`:

```text
def bad(a: float(N)): float(N) as (a + true)
```

```sh
cargo run --quiet -- target/type-error.ot --no-pretty
```

Expected diagnostic (exit status 1):

```text
target/type-error.ot:1:36: error: operator operands must have the same scalar type
error: could not compile `target/type-error.ot` due to 1 previous error
```

## Language behavior and current limits

The output is Python with `import torch`, a signature docstring for each
function, and a shared `_ox_broadcast` decorator. Declared ranks describe each
function's core operation; extra leading dimensions are batch prefixes. The
helper aligns prefixes at the end, requires overlapping dimensions to match
exactly, and applies `torch.vmap` once per batch axis. Missing leading axes are
allowed; singleton expansion of an overlapping axis is not. Scalar arguments
are converted with `torch.as_tensor`, while existing tensors retain their
storage and gradients. No runtime shape solver is generated.

For example, `ones(a: float(N))` called with a tensor shaped `(2,3,4)` returns
ones shaped `(2,3,4)`, with `N=4` and batch prefix `(2,3)`. This also works when
the comprehension body is constant or only indexes an erased unit domain.
Reductions consume declared trailing axes and preserve batch axes. `@` is
matrix-matrix multiplication; both operands must have at least two core
dimensions, with leading batch axes allowed.

Comprehensions become nested `torch.stack` calls around Python list
comprehensions. Output indices determine the outer axes; omitted indices follow
in alphabetical order. Reduction prefixes are called on each omitted axis,
starting with the last. There are no einsum or other pattern optimizations yet.
Indexing uses trailing axes (`a[..., i, j]`) to preserve leading batch axes.
An empty iteration axis produces PyTorch's normal `torch.stack([])` error.
Nested comprehensions are not yet supported by the type checker.

Unit values, including `new`, erase to `None`. Loop bounds come directly from
input tensor axes or ordinary arithmetic on those extents. Shapes with no
available tensor extent produce a compile-time diagnostic rather than adding
runtime inference. See [the type specification](docs/type-specification.md)
for evaluation order, shape types, and unit iteration domains.

## Add a built-in

Add a `BuiltinFunction` to `builtins()` in `src/transpile.rs`, specifying its
OxTorch name, type signature, and Python target, such as `torch.sin`. The type
checker receives the signature, and the transpiler substitutes the target at
call sites. The default registry is empty. Targets implement their declared
core operation and must support `torch.vmap`. The generated adapter lifts each
built-in over extra leading axes, so a vector-to-scalar `torch.sum` target
reduces each vector independently rather than also summing its batch axes.

Run `cargo test` for compiler tests and generated-source checks. When `python3`
has PyTorch installed, execution tests also cover results, native broadcasting,
comprehensions, gradients, and PyTorch's empty-stack error.

## Testing and documentation

The CLI uses clap for the input path, optional `--output` (`-o`) path,
`--no-pretty`, `--help`, and `--version`. Compiler diagnostics go to stderr;
compilation and I/O failures return a nonzero exit status. Output files are
written only after compilation succeeds.

Function signatures are collected before any body is checked. Rayon checks
function bodies and generates Python for different functions in parallel.
Each function owns its mutable state, and results retain declaration order.
Set `RAYON_NUM_THREADS` to control the worker count (for example,
`RAYON_NUM_THREADS=4 cargo run -- example/transpile.ot`).

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo doc --document-private-items
# Open target/doc/oxtorch/index.html, or add --open to cargo doc.
```

Tests include lexical and syntax errors, lowering, type checking, generated
Python syntax and PyTorch execution, CLI file/stream behavior, and deterministic
output and diagnostics with one versus four Rayon workers. Python syntax tests
require `python3`; PyTorch execution tests run when that interpreter has `torch`.
Rustdoc examples run as part of `cargo test`. Documentation added by Codex is
marked “Generated by Codex.”

Coverage is optional, with no percentage threshold. To measure it using
[cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov):

```sh
cargo install cargo-llvm-cov --locked
rustup component add llvm-tools-preview
cargo llvm-cov --html
# Open target/llvm-cov/html/index.html.
```
