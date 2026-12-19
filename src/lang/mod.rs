//! Reading JVM sources: lexer, declaration model, parsers.
//!
//! The parsers are deliberately tolerant. A file that does not parse yields a partial
//! model plus [`issue::Issue`]s; the scan keeps going and the UI shows what was skipped.

pub mod common;
pub mod doc;
pub mod issue;
pub mod java;
pub mod jvm;
pub mod kotlin;
pub mod lexer;
pub mod parser;
pub mod typeexpr;

pub use jvm::{ClassDecl, FileModel, Member, PropDecl};
pub use parser::parse;
