use core::error;
use std::{env, fs};

use itertools::Itertools;
use string_interner::DefaultStringInterner;

use crate::{errors::ErrorPrinter, lexer::Lexer, pretyper::definition, typer::definitions};

mod errors;
mod lexer;
mod parser;
mod typer;
mod pretyper;
mod transpile;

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

            let typed = definitions(pretyper_expr, &interner);

            if !typed.errors.is_empty() {
                error_printer.report(&typed.errors);
                return;
            }

            println!("{:?}", typed.definitions);


        }
        Err(err) => {
            panic!("Error {} reading file '{}'.", err, path);
        }
    }
}
