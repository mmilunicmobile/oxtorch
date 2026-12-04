use std::{env, fs};

use itertools::Itertools;
use string_interner::DefaultStringInterner;

use crate::{
    errors::ErrorPrinter,
    lexer::Lexer,
    pretyper::definition,
    typer::{definitions, definitions_with_functions},
};

mod errors;
mod lexer;
mod parser;
mod pretyper;
mod transpile;
mod typer;

fn main() {
    let args: Vec<String> = env::args().collect();
    let path = args.get(1).expect("requires 2 arguments");

    match fs::read_to_string(path) {
        Ok(contents) => {
            let mut interner: DefaultStringInterner = DefaultStringInterner::new();
            let (mut name, lexer_errors) =
                Lexer::new(&contents, |identifier| interner.get_or_intern(identifier));
            let error_printer = ErrorPrinter::new(path, &contents);
            let (expr, parser_errors) = match parser::expr(&mut name) {
                Ok(expr) => (expr, Vec::new()),
                Err(errors) => (Vec::new(), errors),
            };

            let all_errors: Vec<errors::CompilerError> = vec![lexer_errors, parser_errors]
                .into_iter()
                .flatten()
                .collect();

            if !all_errors.is_empty() {
                error_printer.report(&all_errors);
                return;
            }

            let parsed_expr = expr.into_iter().map(|a| definition(a, &interner));

            let (pretyper_expr, pretyper_err): (Vec<_>, Vec<_>) = parsed_expr.partition_result();

            let pretyper_err: Vec<_> = pretyper_err.into_iter().flatten().collect();

            if !pretyper_err.is_empty() {
                error_printer.report(&pretyper_err);
                return;
            }

            let builtins = transpile::builtins();
            let functions = transpile::builtin_signatures(&builtins, &mut interner);
            let typed = if functions.is_empty() {
                definitions(pretyper_expr, &interner)
            } else {
                definitions_with_functions(pretyper_expr, &interner, functions)
            };

            if !typed.errors.is_empty() {
                error_printer.report(&typed.errors);
                return;
            }

            match transpile::transpile_to_torch(&typed.definitions, &interner, &builtins) {
                Ok(source) => print!("{source}"),
                Err(error) => error_printer.report(&[error]),
            }
        }
        Err(err) => {
            panic!("Error {} reading file '{}'.", err, path);
        }
    }
}
