//! VBA: the language ([MS-VBAL]).

pub mod ast;
pub mod builtins;
pub mod currency;
mod dates;
pub mod decimal;
pub mod dictionary;
#[cfg(test)]
mod easy_v59_tests;
mod format;
pub mod interp;
pub mod lexer;
pub mod ops;
mod ops_context;
pub mod parser;
mod random;
mod regional;
pub mod single;
mod standard;
mod strings;
pub mod value;

pub use interp::{Failure, Interp, Program};

mod editor;

#[cfg(test)]
mod date_random_tests;

#[cfg(test)]
mod text_io_tests;

mod strconv;
pub mod text;

mod financial;

#[cfg(test)]
mod easy_v62_tests;

mod code_units;
mod date_literal;

#[cfg(test)]
mod language_v63_tests;
